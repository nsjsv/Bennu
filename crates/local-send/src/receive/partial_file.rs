//! 收到一半的文件：写在旁边的隐藏名「.名字.part」里，收完、校验过才换成正式名。正式名一出现就是完整的：
//! 中途断了、程序被杀，不会留下一个名字正常、内容只有半截的文件。
//!
//! 半成品只归收它的那一次上传：没收完就离开，它跟着删掉。会话、别的上传都不碰它，也就删不到别人的文件。

use std::io;
use std::path::{Path, PathBuf};

use file_core::{hidden_sibling_path, rename_to_free_name, EntryNameKind};
use tokio::fs::File;

use super::destination::numbered_names;

#[derive(Debug)]
pub(super) struct PartialFile {
    /// 正式名（重名时还要编号）。
    wanted: PathBuf,
    /// 换成正式名之后没有。
    part: Option<PathBuf>,
}

impl PartialFile {
    pub(super) async fn create(directory: &Path, file_name: &str) -> io::Result<(Self, File)> {
        let wanted = directory.join(file_name);
        let part = hidden_sibling_path(&wanted, ".part");
        let name = part.file_name().expect("刚起的名字").to_string_lossy();
        for candidate in numbered_names(&name, EntryNameKind::File) {
            let part = part.with_file_name(candidate);
            match File::create_new(&part).await {
                Ok(file) => {
                    let part = Some(part);
                    return Ok((Self { wanted, part }, file));
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(super::destination::too_many_collisions())
    }

    /// 收完了：换成正式名，已经有同名的就编号，绝不盖掉。
    pub(super) async fn publish(mut self) -> io::Result<PathBuf> {
        let part = self.part.clone().expect("只换一次名");
        let wanted = self.wanted.clone();
        let published = tokio::task::spawn_blocking(move || {
            let name = wanted.file_name().expect("文件都有名字").to_string_lossy();
            for candidate in numbered_names(&name, EntryNameKind::File) {
                let target = wanted.with_file_name(candidate);
                match rename_to_free_name(&part, &target) {
                    Ok(()) => return Ok(target),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
            }
            Err(super::destination::too_many_collisions())
        })
        .await
        .map_err(io::Error::other)??;
        self.part = None;
        Ok(published)
    }
}

impl Drop for PartialFile {
    fn drop(&mut self) {
        let Some(part) = self.part.take() else {
            return;
        };
        if let Err(error) = std::fs::remove_file(&part) {
            tracing::warn!(
                event = "localsend_partial_file_not_removed",
                path = %part.display(),
                %error,
                "could not remove a partially received file"
            );
        }
    }
}
