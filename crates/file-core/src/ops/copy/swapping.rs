//! 替换时把完整的新内容换上去：旧的先挪成旁边的隐藏备份，换不上去就放回来，没换成的新内容删掉。

use std::path::{Path, PathBuf};

use crate::ops::{no_replace_rename_error, UnrestoredEntry};
use crate::transfer_conflict::first_available_entry_path;
use crate::{delete_path_permanently, hidden_sibling_path, EntryNameKind, FileError};

use super::placement::{copy_error, rename_without_replacing};

/// 没换上去的那一整份新内容：都是这次拷过来的，源和旧的都没动，删掉。删不掉就返回它在哪，撤销还收得走。
pub(super) async fn discard_staged(part: PathBuf) -> Option<PathBuf> {
    let error = delete_path_permanently(&part).await.err()?;
    tracing::warn!(%error, "an unfinished replacement could not be removed");
    Some(part)
}

/// 新的已经完整放在 `part`：旧的挪成同目录下的隐藏备份，新的改成正式名，返回备份在哪。
/// 换不进去时报的是“复制 `from` 到 `to`”，不报中间的临时名。
pub(super) async fn swap_in(from: &Path, part: &Path, to: &Path) -> Result<PathBuf, FileError> {
    let backup = first_available_entry_path(&backup_path(to), EntryNameKind::Directory).await?;
    rename_without_replacing(to, &backup)
        .await
        .map_err(|error| copy_error(from, to, error.into_io_error()))?;
    if let Err(error) = rename_without_replacing(part, to).await {
        let cause = copy_error(from, to, error.into_io_error());
        return Err(not_swapped(cause, put_back(&backup, to).await));
    }
    Ok(backup)
}

/// 新的换不进去：把旧的从 `backup` 挪回 `to`，两样都还在。
pub(super) async fn put_back(backup: &Path, to: &Path) -> Result<(), UnrestoredEntry> {
    rename_without_replacing(backup, to)
        .await
        .map_err(|error| UnrestoredEntry {
            original: to.to_path_buf(),
            current: backup.to_path_buf(),
            error: no_replace_rename_error(error, backup, to),
        })
}

/// 旧的没能挪回去时（那个名字又被占了、盘拔了）连它此刻在哪一起报：它在隐藏的名字下，不说就等于丢了。
pub(super) fn not_swapped(cause: FileError, old: Result<(), UnrestoredEntry>) -> FileError {
    match old {
        Ok(()) => cause,
        Err(unrestored) => FileError::EntryMovesIncomplete {
            cause: Box::new(cause),
            unrestored: vec![unrestored],
            leftover_entries: Vec::new(),
        },
    }
}

/// 替换时旧目标挪去的地方：同目录下的隐藏名，删掉之前出了事用户还找得到。
pub(super) fn backup_path(to: &Path) -> PathBuf {
    hidden_sibling_path(to, ".replaced")
}
