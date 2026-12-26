//! 放的位置和源互相套住、就是同一个的几种情况：文件夹放进它自己里面，替换掉装着源的文件夹，链接替换掉它自己指着的东西。
//!
//! 按设备号 + inode 一路往上认上级，不比字面路径：经符号链接、bind mount 写出的路径字面上不在
//! 里面，实际在。这些都只在一次复制、移动的顶层查：顶层没套住，下面的子项也套不住；替换也只出现在
//! 顶层，合并下去的子项不是合并就是跳过。

use std::fs::Metadata;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::FileError;

use super::super::run_blocking;
use super::placement::copy_error;

/// 文件夹不能放进它自己里面：一边放一边在源里长出新东西，会一直递归到路径过长、写满盘。
pub(super) async fn ensure_directory_is_not_placed_inside_itself(
    from: &Path,
    to: &Path,
    source_metadata: &Metadata,
) -> Result<(), FileError> {
    if !source_metadata.is_dir() {
        return Ok(());
    }
    let source = Identity::of(source_metadata);
    let (from, to) = (from.to_path_buf(), to.to_path_buf());
    run_blocking(move || {
        if parent_lies_in(&to, source).map_err(|error| copy_error(&from, &to, error))? {
            return Err(FileError::InvalidInput {
                path: to,
                message: "cannot copy a directory into itself".to_owned(),
            });
        }
        Ok(())
    })
    .await
}

/// 换上去的东西不能靠被换掉的活着：旧目标里装着源、源是链接而它指着的就在旧目标里（或就是它），替换完
/// 源和它指着的内容一起没了。在动旧目标之前拒绝。
pub(super) async fn ensure_replacement_outlives_the_target(
    from: &Path,
    to: &Path,
    source_metadata: &Metadata,
    target_metadata: &Metadata,
) -> Result<(), FileError> {
    let target = Identity::of(target_metadata);
    let source_is_link = source_metadata.is_symlink();
    let target_is_directory = target_metadata.is_dir();
    let (from, to) = (from.to_path_buf(), to.to_path_buf());
    run_blocking(move || {
        let refused = |to: PathBuf, message: &str| {
            Err(FileError::InvalidInput {
                path: to,
                message: message.to_owned(),
            })
        };
        if target_is_directory
            && parent_lies_in(&from, target).map_err(|error| copy_error(&from, &to, error))?
        {
            return refused(
                to,
                "cannot replace a target directory that contains the source path",
            );
        }
        if source_is_link && link_leads_into(&from, target) {
            return refused(
                to,
                "cannot replace an item with a link that points to it or into it",
            );
        }
        Ok(())
    })
    .await
}

/// 源和目标不能是同一个文件：同一个文件的两个硬链接、经链接目录写成两条路径的同一个。改名盖上去什么也不做却说做成了，
/// 文件夹合并进它自己会把里面的空文件夹当搬空了的删掉。
pub(super) fn ensure_target_is_another_item(
    to: &Path,
    source_metadata: &Metadata,
    target_metadata: &Metadata,
) -> Result<(), FileError> {
    if Identity::of(source_metadata) != Identity::of(target_metadata) {
        return Ok(());
    }
    Err(FileError::InvalidInput {
        path: to.to_path_buf(),
        message: "the source and the target are the same item".to_owned(),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
}

impl Identity {
    fn of(metadata: &Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        }
    }
}

/// `path` 的某一级上级是不是 `directory` 这个目录。
fn parent_lies_in(path: &Path, directory: Identity) -> io::Result<bool> {
    path.parent()
        .map_or(Ok(false), |parent| is_or_lies_in(parent, directory))
}

fn is_or_lies_in(path: &Path, directory: Identity) -> io::Result<bool> {
    let mut ancestor = std::fs::canonicalize(path)?;
    loop {
        if Identity::of(&std::fs::metadata(&ancestor)?) == directory {
            return Ok(true);
        }
        if !ancestor.pop() {
            return Ok(false);
        }
    }
}

/// 从链接一步步走下去，路过 `target` 或它里面。走不下去的（断了、进不去、绕成圈）到不了刚刚才查到的
/// `target`，不算。
fn link_leads_into(link: &Path, target: Identity) -> bool {
    /// 内核解析一条路径最多跟这么多个链接。
    const LINKS_FOLLOWED: usize = 40;
    let mut hop = link.to_path_buf();
    for _ in 0..LINKS_FOLLOWED {
        let (Ok(points_to), Some(directory)) = (std::fs::read_link(&hop), hop.parent()) else {
            return false;
        };
        hop = directory.join(points_to);
        let Ok(metadata) = std::fs::symlink_metadata(&hop) else {
            return false;
        };
        // 链接本身的上级按它所在的目录算；写成 `..`、`/` 的没有名字，就是那个目录。
        let directory = match (hop.file_name(), hop.parent()) {
            (Some(_), Some(parent)) => parent,
            _ => &hop,
        };
        if Identity::of(&metadata) == target || is_or_lies_in(directory, target).unwrap_or(false) {
            return true;
        }
    }
    false
}
