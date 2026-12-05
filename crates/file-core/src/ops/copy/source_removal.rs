//! 跨盘移动怎么删源：每项放好之后，核对源从开始复制到现在没被改过才删；目录等子项都移走之后删，
//! 里面还有东西（合并时跳过的、移动期间新出现的）就留着它。

use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use tokio::fs;

use crate::FileError;

use super::super::transfer_object::TransferSourceObject;
use super::placement::move_error;

/// 放好之后源怎么办：复制留着；跨盘移动核对没变就删；替换的跨盘移动先记下，等新内容换到正式名字之后
/// 再删（见 [`SourceRemovals`]）。
#[derive(Clone, Copy)]
pub(super) enum SourceAfterPlacement<'a> {
    Keep,
    Remove,
    RemoveAfterSwap(&'a SourceRemovals),
}

/// 替换的跨盘移动：新内容先完整放进旁边的 `.part`，再换到正式名字。放的时候就删源的话，换不进去、
/// 取消、出错时源已经空了，东西只剩在 `.part` 里；所以放的时候只记下，换进去之后才按记下的先后删。
#[derive(Default)]
pub(super) struct SourceRemovals {
    /// 放好的先后：子项总在装着它的目录之前，按这个顺序删，删目录时它已经空了。
    pending: Mutex<Vec<PendingRemoval>>,
}

enum PendingRemoval {
    Item {
        source: PathBuf,
        target: PathBuf,
        snapshot: SourceSnapshot,
    },
    Directory(PathBuf),
}

impl SourceRemovals {
    fn record(&self, removal: PendingRemoval) {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(removal);
    }

    /// 新内容已经换到正式名字：按放好的先后删源。报错带的目标路径还是放的时候的（`.part` 里的）。
    pub(super) async fn remove_moved_sources(self) -> Result<(), FileError> {
        let pending = self
            .pending
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        for removal in pending {
            match removal {
                PendingRemoval::Item {
                    source,
                    target,
                    snapshot,
                } => remove_unchanged_source(&source, &target, snapshot).await?,
                PendingRemoval::Directory(source) => remove_emptied_directory(&source).await?,
            }
        }
        Ok(())
    }
}

/// 一项放好之后：跨盘移动时，源从开始复制到现在没被改过（设备、inode、大小、修改与变更时间都一样）才删。
pub(super) async fn remove_placed_source(
    from: &Path,
    to: &Path,
    source_object: &TransferSourceObject,
    source_after: SourceAfterPlacement<'_>,
) -> Result<(), FileError> {
    let snapshot = SourceSnapshot::of(&source_object.metadata);
    match source_after {
        SourceAfterPlacement::Keep => Ok(()),
        SourceAfterPlacement::Remove => remove_unchanged_source(from, to, snapshot).await,
        SourceAfterPlacement::RemoveAfterSwap(removals) => {
            removals.record(PendingRemoval::Item {
                source: from.to_path_buf(),
                target: to.to_path_buf(),
                snapshot,
            });
            Ok(())
        }
    }
}

/// 一个目录的子项都放好之后。
pub(super) async fn remove_placed_source_directory(
    source: &Path,
    source_after: SourceAfterPlacement<'_>,
) -> Result<(), FileError> {
    match source_after {
        SourceAfterPlacement::Keep => Ok(()),
        SourceAfterPlacement::Remove => remove_emptied_directory(source).await,
        SourceAfterPlacement::RemoveAfterSwap(removals) => {
            removals.record(PendingRemoval::Directory(source.to_path_buf()));
            Ok(())
        }
    }
}

async fn remove_unchanged_source(
    from: &Path,
    to: &Path,
    snapshot: SourceSnapshot,
) -> Result<(), FileError> {
    let now = fs::symlink_metadata(from)
        .await
        .map_err(|source| move_error(from, to, source))?;
    if snapshot != SourceSnapshot::of(&now) {
        return Err(move_error(
            from,
            to,
            io::Error::other("the source changed while it was being moved; it was kept"),
        ));
    }
    fs::remove_file(from)
        .await
        .map_err(|source| FileError::Delete {
            path: from.to_path_buf(),
            source,
        })
}

async fn remove_emptied_directory(source: &Path) -> Result<(), FileError> {
    match fs::remove_dir(source).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
        Err(source_error) => Err(FileError::Delete {
            path: source.to_path_buf(),
            source: source_error,
        }),
    }
}

/// 认一个源有没有被改过要比的几样。只留这几个数，不留整份元数据：替换的移动要为每个文件记一份。
#[derive(Clone, Copy, PartialEq, Eq)]
struct SourceSnapshot {
    device: u64,
    inode: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl SourceSnapshot {
    fn of(metadata: &std::fs::Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            len: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}
