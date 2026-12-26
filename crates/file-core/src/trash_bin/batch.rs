use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::catalog::revalidate_trash_location;
use super::model::{
    TrashEntryIdentity, TrashLocationGuard, TrashObjectIdentity, TrashRestoreEntry,
};
use super::operations::{
    remove_trash_info, remove_trash_payload, restore_target, verify_entry_identity_with_locations,
    verify_trash_info_identity,
};
use crate::ops::{move_without_replacing, run_blocking, SystemEntryFilesystem};
use crate::FileError;

/// 一个批次内已通过全套目录验证的 Trash location,以 trash_root 身份为缓存键。
/// 命中即跳过整套目录重验;整个回收站被外力替换时键失配会重新全套验证,
/// 而 files/info 子树被换的场景由逐条 payload/info 的 inode 比对兜底。
#[derive(Default)]
pub(super) struct VerifiedTrashLocations {
    verified: HashMap<PathBuf, TrashObjectIdentity>,
}

impl VerifiedTrashLocations {
    pub(super) fn revalidate_once(
        &mut self,
        location: &TrashLocationGuard,
    ) -> Result<(), FileError> {
        let root = &location.trash_root;
        if self
            .verified
            .get(&root.path)
            .is_some_and(|verified| *verified == root.identity)
        {
            return Ok(());
        }
        revalidate_trash_location(location)?;
        self.verified
            .insert(root.path.clone(), root.identity.clone());
        Ok(())
    }
}

/// 批量回收站条目操作的共享验证上下文:同一批条目共享的位置全套验证整批只做
/// 一次,逐条的身份快照比对(payload/info 的 inode 级确认)逐条保留。调用侧在
/// 一个循环里通过同一实例处理整批条目,实例丢弃即批次结束。
#[derive(Default, Clone)]
pub struct TrashVerificationBatch {
    locations: Arc<Mutex<VerifiedTrashLocations>>,
}

impl TrashVerificationBatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// 单条入口复用同一实现,空缓存退化为逐条全套位置验证。
    pub(super) fn single_entry() -> Self {
        Self::new()
    }

    pub async fn delete_entry(&self, entry: TrashRestoreEntry) -> Result<(), FileError> {
        let locations = self.locations.clone();
        run_blocking(move || delete_entry_on_batch(&entry, &locations)).await
    }

    pub async fn restore_entry(&self, entry: TrashRestoreEntry) -> Result<PathBuf, FileError> {
        let locations = self.locations.clone();
        run_blocking(move || restore_entry_on_batch(&entry, &locations)).await
    }
}

fn verify_identity(
    entry: &TrashRestoreEntry,
    locations: &Mutex<VerifiedTrashLocations>,
) -> Result<TrashEntryIdentity, FileError> {
    let mut locations = locations.lock().expect("trash batch locations mutex");
    verify_entry_identity_with_locations(entry, &mut locations)
}

fn restore_entry_on_batch(
    entry: &TrashRestoreEntry,
    locations: &Mutex<VerifiedTrashLocations>,
) -> Result<PathBuf, FileError> {
    let identity = verify_identity(entry, locations)?;
    let target = restore_target(entry)?;
    let not_moved = |source| FileError::Move {
        from: entry.trash_path.clone(),
        to: target.clone(),
        source,
    };
    if let Some(parent) = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(not_moved)?;
    }
    move_without_replacing(&mut SystemEntryFilesystem, &entry.trash_path, &target)
        .map_err(|error| not_moved(error.into_io_error()))?;
    // payload 移走后凭据若被换过必然 inode 失配,逐条信息验证足够;
    // 位置级全套验证已由批次缓存覆盖。
    verify_trash_info_identity(entry, &identity)?;
    remove_trash_info(entry)?;
    Ok(target)
}

fn delete_entry_on_batch(
    entry: &TrashRestoreEntry,
    locations: &Mutex<VerifiedTrashLocations>,
) -> Result<(), FileError> {
    let identity = verify_identity(entry, locations)?;
    remove_trash_payload(entry)?;
    verify_trash_info_identity(entry, &identity)?;
    remove_trash_info(entry)
}
