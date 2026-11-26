use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use file_core::{DirectoryDiscovery, DirectoryEntry};

use super::{DirectoryOrderPhase, ExpandedDirectory, ExpandedDirectoryStatus};
use file_operations::{
    completed_migrations_change_path, path_after_completed_migrations, CompletedPathMigration,
};

pub(super) fn migrate_directory_entries(
    entries: &mut [DirectoryEntry],
    migrations: &[CompletedPathMigration],
) {
    for entry in entries {
        migrate_directory_entry(entry, migrations);
    }
}

pub(super) fn migrate_directory_entry(
    entry: &mut DirectoryEntry,
    migrations: &[CompletedPathMigration],
) {
    let migrated_path = path_after_completed_migrations(entry.path(), migrations);
    if migrated_path != entry.path() {
        entry.relocate(migrated_path);
    }
}

pub(super) fn migrate_optional_path(
    path: &mut Option<PathBuf>,
    migrations: &[CompletedPathMigration],
) {
    if let Some(path) = path {
        *path = path_after_completed_migrations(path, migrations);
    }
}

pub(super) fn retain_optional_path_outside_subtree(path: &mut Option<PathBuf>, subtree: &Path) {
    if path
        .as_ref()
        .is_some_and(|candidate| candidate.starts_with(subtree))
    {
        *path = None;
    }
}

pub(super) fn migrate_path_set(
    paths: &mut HashSet<PathBuf>,
    migrations: &[CompletedPathMigration],
) {
    *paths = paths
        .drain()
        .map(|path| path_after_completed_migrations(&path, migrations))
        .collect();
}

pub(super) fn migrate_path_map_keys<Value>(
    paths: &mut HashMap<PathBuf, Value>,
    migrations: &[CompletedPathMigration],
) {
    *paths = paths
        .drain()
        .map(|(path, value)| (path_after_completed_migrations(&path, migrations), value))
        .collect();
}

pub(super) fn detach_directory_discovery(
    entries: &mut [DirectoryEntry],
    discovery: &mut Option<DirectoryDiscovery>,
    order_phase: &mut DirectoryOrderPhase,
) {
    // 条目和扫描列表共用同一份记录，补上的文件信息已经在条目里，只是序号不再指向任何列表。
    if discovery.take().is_some() {
        for entry in entries {
            entry.detach_from_discovery();
        }
    }
    if let DirectoryOrderPhase::WaitingForMetadata {
        field, direction, ..
    } = *order_phase
    {
        *order_phase = DirectoryOrderPhase::Ready { field, direction };
    }
}

pub(super) fn migrate_expanded_directories(
    directories: &mut HashMap<PathBuf, ExpandedDirectory>,
    migrations: &[CompletedPathMigration],
) {
    *directories = directories
        .drain()
        .filter_map(|(path, mut directory)| {
            // 路径一条都没变的展开目录原样留着：取消它的加载、丢掉扫描记录只会让它
            // 下一次变化退回整目录重扫。
            if !completed_migrations_change_path(&path, migrations)
                && !directory
                    .entries
                    .iter()
                    .any(|entry| completed_migrations_change_path(entry.path(), migrations))
            {
                return Some((path, directory));
            }
            if let Some(cancellation) = directory.load_cancel.take() {
                cancellation.cancel();
            }
            if matches!(directory.status, ExpandedDirectoryStatus::Loading) {
                return None;
            }
            directory.status = directory.status.scan_abandoned();
            detach_directory_discovery(
                directory.entries.make_mut(),
                &mut directory.directory_discovery,
                &mut directory.directory_order_phase,
            );
            migrate_directory_entries(directory.entries.make_mut(), migrations);
            Some((
                path_after_completed_migrations(&path, migrations),
                directory,
            ))
        })
        .collect();
}

pub(super) fn cancel_and_clear_expanded_directories(
    directories: &mut HashMap<PathBuf, ExpandedDirectory>,
) {
    for directory in directories.values_mut() {
        if let Some(cancellation) = directory.load_cancel.take() {
            cancellation.cancel();
        }
    }
    directories.clear();
}
