//! 跨盘移动怎么删源：放好的先只记下；全部放完、目标盘的内容真写到盘上之后，核对源从开始复制到现在没被改过
//! 才删。目录等子项都删了再删，里面还有东西（合并时跳过的、移动期间新出现的）就留着它。
//!
//! 边放边删会丢东西：内容还在内存里没写到盘上时断电、拔盘，源已经没了，目标是空的。

use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::FileError;

use super::super::transfer_object::TransferSourceObject;
use super::super::{rebased_path, run_blocking};
use super::placement::move_error;
use super::FileOperationControls;

/// 放好之后源怎么办：复制留着；跨盘移动记下，等刷盘之后删。
#[derive(Clone, Copy)]
pub(super) enum SourceAfterPlacement<'a> {
    Keep,
    RemoveLater(&'a MovedSources),
}

/// 一次移动任务写过的文件系统，一个任务共用一份：一批里有上万项时各开各的会把描述符用完。
///
/// 写之前就打开：内核把写盘失败报给出错之前打开的描述符，放完再开就看不到放的途中出的错。
#[derive(Debug, Default)]
pub struct WrittenFilesystems {
    by_device: Mutex<BTreeMap<u64, Arc<WrittenDirectory>>>,
    /// 写过自己打不开的目录（以管理员身份写的）：不知道在哪个文件系统上，刷盘时全部刷。
    wrote_out_of_reach: AtomicBool,
}

#[derive(Debug)]
struct WrittenDirectory {
    path: PathBuf,
    handle: File,
}

impl WrittenFilesystems {
    /// 往 `directory` 里写之前先记下。
    pub fn watch(&self, directory: &Path) -> io::Result<()> {
        match self.watch_filesystem_of(directory) {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                self.wrote_out_of_reach.store(true, Ordering::Relaxed);
                Ok(())
            }
            watched => watched,
        }
    }

    fn watch_filesystem_of(&self, directory: &Path) -> io::Result<()> {
        let device = std::fs::metadata(directory)?.dev();
        let mut by_device = self
            .by_device
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let std::collections::btree_map::Entry::Vacant(entry) = by_device.entry(device) {
            entry.insert(Arc::new(WrittenDirectory {
                path: directory.to_path_buf(),
                handle: open_on_filesystem(directory, device)?,
            }));
        }
        Ok(())
    }

    /// 等写过的都真到盘上。写不下去（盘坏了、拔了）时报错，源都还在；等的时候可以取消。
    pub async fn flush(&self, controls: &mut FileOperationControls) -> Result<(), FileError> {
        let written = self
            .by_device
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let wrote_out_of_reach = self.wrote_out_of_reach.load(Ordering::Relaxed);
        let flushed = run_blocking(move || {
            if wrote_out_of_reach {
                rustix::fs::sync();
            }
            for directory in written {
                flush_filesystem(&directory.handle).map_err(|source| FileError::Flush {
                    path: directory.path.clone(),
                    source,
                })?;
            }
            Ok(())
        });
        tokio::select! {
            flushed = flushed => flushed,
            interruption = controls.interrupted() => Err(interruption),
        }
    }
}

/// `directory` 自己不让打开（以管理员身份往里写的）就打开它上面同一个文件系统的：刷盘、报错都一样，全部刷则
/// 听不到写盘失败。
fn open_on_filesystem(directory: &Path, device: u64) -> io::Result<File> {
    let mut refused = None;
    for ancestor in directory.ancestors() {
        if std::fs::metadata(ancestor)?.dev() != device {
            break;
        }
        match File::open(ancestor) {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => refused = Some(error),
            opened => return opened,
        }
    }
    Err(refused.expect("自己就在这个文件系统上，至少试过一次"))
}

/// 盘已经没了的文件系统，有的（exFAT、旧内核上的 ext4）`syncfs` 什么也不写就说好了；`fsync` 会报错，再问它一声。
fn flush_filesystem(directory: &File) -> io::Result<()> {
    rustix::fs::syncfs(directory)?;
    match rustix::fs::fsync(directory) {
        // 这个文件系统的目录不能单独刷：只有 syncfs 的回答。
        Err(rustix::io::Errno::INVAL) => Ok(()),
        flushed => Ok(flushed?),
    }
}

/// 一项移动里已经放好、等着删的源。
#[derive(Debug)]
pub struct MovedSources {
    written: Arc<WrittenFilesystems>,
    /// 放好的先后：子项总在装着它的目录之前，按这个顺序删，删目录时它已经空了。
    placed: Mutex<Vec<PlacedSource>>,
}

#[derive(Debug)]
enum PlacedSource {
    Item {
        source: PathBuf,
        target: PathBuf,
        snapshot: SourceSnapshot,
    },
    Directory(PathBuf),
}

impl MovedSources {
    pub fn new(written: Arc<WrittenFilesystems>) -> Self {
        Self {
            written,
            placed: Mutex::default(),
        }
    }

    /// 同一个文件系统上的移动是改名，没有要删的。
    pub fn is_empty(&self) -> bool {
        self.placed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    /// 接下来要往 `directory` 里写。
    pub(super) async fn will_write_into(
        &self,
        from: &Path,
        directory: &Path,
    ) -> Result<(), FileError> {
        let (written, from, directory) = (
            self.written.clone(),
            from.to_path_buf(),
            directory.to_path_buf(),
        );
        run_blocking(move || {
            written
                .watch(&directory)
                .map_err(|source| move_error(&from, &directory, source))
        })
        .await
    }

    fn record(&self, placed: PlacedSource) {
        self.placed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(placed);
    }

    /// 替换时先放在 `staged` 里的，换到 `final_root` 之后才算放好。
    pub(super) fn staged(&self) -> Self {
        Self::new(self.written.clone())
    }

    pub(super) fn absorb_swapped_in(&self, staged: Self, staged_root: &Path, final_root: &Path) {
        let staged = staged
            .placed
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        self.placed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(staged.into_iter().map(|placed| match placed {
                PlacedSource::Item {
                    source,
                    target,
                    snapshot,
                } => PlacedSource::Item {
                    source,
                    target: rebased_path(target, staged_root, final_root),
                    snapshot,
                },
                directory @ PlacedSource::Directory(_) => directory,
            }));
    }

    /// 目标都到盘上之后（[`WrittenFilesystems::flush`]）才能调。一个删不掉不拦其它的，报第一个错；被改过的留着。
    pub async fn remove(self, controls: &FileOperationControls) -> Result<(), FileError> {
        let controls = controls.clone();
        run_blocking(move || {
            let mut first_error = None;
            for placed in self
                .placed
                .into_inner()
                .unwrap_or_else(PoisonError::into_inner)
            {
                if let Some(interruption) = controls.interruption() {
                    return Err(interruption);
                }
                let removed = match placed {
                    PlacedSource::Item {
                        source,
                        target,
                        snapshot,
                    } => remove_unchanged_source(&source, &target, snapshot),
                    PlacedSource::Directory(source) => remove_emptied_directory(&source),
                };
                if let Err(error) = removed {
                    first_error.get_or_insert(error);
                }
            }
            first_error.map_or(Ok(()), Err)
        })
        .await
    }
}

impl SourceAfterPlacement<'_> {
    /// 一项放好之后。
    pub(super) fn item_placed(self, from: &Path, to: &Path, source_object: &TransferSourceObject) {
        match self {
            Self::Keep => {}
            Self::RemoveLater(moved) => moved.record(PlacedSource::Item {
                source: from.to_path_buf(),
                target: to.to_path_buf(),
                snapshot: SourceSnapshot::of(&source_object.metadata),
            }),
        }
    }

    /// 一个目录的子项都放好之后。
    pub(super) fn directory_placed(self, source: &Path) {
        match self {
            Self::Keep => {}
            Self::RemoveLater(moved) => {
                moved.record(PlacedSource::Directory(source.to_path_buf()));
            }
        }
    }

    /// 接下来要往已有的 `directory` 里写：它可能是另一个文件系统的挂载点。
    pub(super) async fn will_write_into(
        self,
        from: &Path,
        directory: &Path,
    ) -> Result<(), FileError> {
        match self {
            Self::Keep => Ok(()),
            Self::RemoveLater(moved) => moved.will_write_into(from, directory).await,
        }
    }
}

fn remove_unchanged_source(
    from: &Path,
    to: &Path,
    snapshot: SourceSnapshot,
) -> Result<(), FileError> {
    let now = std::fs::symlink_metadata(from).map_err(|source| move_error(from, to, source))?;
    if !snapshot.still_describes(&now) {
        return Err(move_error(
            from,
            to,
            io::Error::other("the source changed while it was being moved; it was kept"),
        ));
    }
    std::fs::remove_file(from).map_err(|source| FileError::Delete {
        path: from.to_path_buf(),
        source,
    })
}

fn remove_emptied_directory(source: &Path) -> Result<(), FileError> {
    match std::fs::remove_dir(source) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
        Err(error) => Err(FileError::Delete {
            path: source.to_path_buf(),
            source: error,
        }),
    }
}

/// 认一个源有没有被改过要比的几样。只留这几个数，不留整份元数据：每个文件都记一份。
#[derive(Debug, Clone, Copy)]
struct SourceSnapshot {
    device: u64,
    inode: u64,
    len: u64,
    modified: (i64, i64),
    /// 有别的硬链接时不比：先删了另一个名字，这个的变更时间也跟着变。
    changed: Option<(i64, i64)>,
}

impl SourceSnapshot {
    fn of(metadata: &std::fs::Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            len: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.nlink() == 1).then(|| (metadata.ctime(), metadata.ctime_nsec())),
        }
    }

    fn still_describes(&self, now: &std::fs::Metadata) -> bool {
        self.device == now.dev()
            && self.inode == now.ino()
            && self.len == now.len()
            && self.modified == (now.mtime(), now.mtime_nsec())
            && self
                .changed
                .is_none_or(|changed| changed == (now.ctime(), now.ctime_nsec()))
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// 以管理员身份往打不开的文件夹里写：同一个文件系统上面那一层打得开，写盘失败照样听得到。
    #[test]
    fn a_folder_that_cannot_be_opened_is_flushed_through_its_parent() {
        let parent = tempfile::tempdir().unwrap();
        let locked = parent.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o300)).unwrap();
        assert!(File::open(&locked).is_err(), "测试不能用 root 跑");

        let written = WrittenFilesystems::default();
        written.watch(&locked).unwrap();

        assert!(!written.wrote_out_of_reach.load(Ordering::Relaxed));
        assert_eq!(written.by_device.lock().unwrap().len(), 1);
    }
}
