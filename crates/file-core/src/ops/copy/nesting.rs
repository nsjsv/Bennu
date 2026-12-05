//! 放的位置和源互相套住的两种情况：文件夹放进它自己里面，替换掉装着源的文件夹。
//!
//! 按设备号 + inode 一路往上认上级，不比字面路径：经符号链接、bind mount 写出的路径字面上不在
//! 里面，实际在。两样都只在一次复制、移动的顶层查：顶层没套住，下面的子项也套不住；替换也只出现在
//! 顶层，合并下去的子项不是合并就是跳过。

use std::fs::Metadata;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::FileError;

use super::super::run_blocking;
use super::placement::copy_error;

/// 文件夹不能放进它自己里面：一边放一边在源里长出新东西，会一直递归到路径过长、写满盘。
pub(super) async fn ensure_directory_is_not_placed_inside_itself(
    from: &Path,
    to: &Path,
    source_metadata: &Metadata,
) -> Result<(), FileError> {
    if source_metadata.is_dir() && lies_under(to, source_metadata, (from, to)).await? {
        return Err(FileError::InvalidInput {
            path: to.to_path_buf(),
            message: "cannot copy a directory into itself".to_owned(),
        });
    }
    Ok(())
}

/// 替换掉的目录里装着源：挪走、删掉旧目标会把源一起带走，在动旧目标之前拒绝。
pub(super) async fn ensure_replace_target_does_not_contain_source(
    from: &Path,
    to: &Path,
    target_metadata: &Metadata,
) -> Result<(), FileError> {
    if target_metadata.is_dir() && lies_under(from, target_metadata, (from, to)).await? {
        return Err(FileError::InvalidInput {
            path: to.to_path_buf(),
            message: "cannot replace a target directory that contains the source path".to_owned(),
        });
    }
    Ok(())
}

/// `path` 的某一级上级是不是 `directory` 这个目录。读不了上级时报的是这次要做的复制 `reported`。
async fn lies_under(
    path: &Path,
    directory: &Metadata,
    reported: (&Path, &Path),
) -> Result<bool, FileError> {
    let Some(parent) = path.parent() else {
        return Ok(false);
    };
    let parent = parent.to_path_buf();
    let (from, to) = (reported.0.to_path_buf(), reported.1.to_path_buf());
    let identity = (directory.dev(), directory.ino());
    run_blocking(move || {
        let walk = || -> io::Result<bool> {
            let mut ancestor = std::fs::canonicalize(&parent)?;
            loop {
                let metadata = std::fs::metadata(&ancestor)?;
                if (metadata.dev(), metadata.ino()) == identity {
                    return Ok(true);
                }
                if !ancestor.pop() {
                    return Ok(false);
                }
            }
        };
        walk().map_err(|source| copy_error(&from, &to, source))
    })
    .await
}
