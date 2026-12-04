use std::collections::HashMap;
use std::path::{Path, PathBuf};

use file_core::DirectoryEntry;

use super::{EntryEdit, ExpandedDirectory, ExpandedDirectoryStatus};
use file_operations::{
    completed_migrations_change_path, path_after_completed_migrations, CompletedPathMigrations,
};

pub(super) fn migrate_directory_entry(
    entry: &mut DirectoryEntry,
    migrations: &CompletedPathMigrations,
) {
    let migrated_path = path_after_completed_migrations(entry.path(), migrations);
    if migrated_path != entry.path() {
        entry.relocate(migrated_path);
    }
}

pub(super) fn migrate_optional_path(
    path: &mut Option<PathBuf>,
    migrations: &CompletedPathMigrations,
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

pub(super) fn migrate_path_map_keys<Value>(
    paths: &mut HashMap<PathBuf, Value>,
    migrations: &CompletedPathMigrations,
) {
    *paths = paths
        .drain()
        .map(|(path, value)| (path_after_completed_migrations(&path, migrations), value))
        .collect();
}

/// 展开目录跟着改名、移动走：被搬走的子项原地换路径（扫描记录、加载都留着，下一次变化还能增量）；
/// 目录自己被搬走时换键，进行中的加载作废（读的是旧路径）。返回各列表的编辑，选中跟着平移。
pub(super) fn migrate_expanded_directories(
    directories: &mut HashMap<PathBuf, ExpandedDirectory>,
    migrations: &CompletedPathMigrations,
) -> Vec<EntryEdit> {
    let mut edits = Vec::new();
    *directories = directories
        .drain()
        .filter_map(|(path, mut directory)| {
            let moved = completed_migrations_change_path(&path, migrations);
            if moved {
                if let Some(cancellation) = directory.load_cancel.take() {
                    cancellation.cancel();
                }
                if matches!(directory.status, ExpandedDirectoryStatus::Loading) {
                    return None;
                }
                directory.status = directory.status.scan_abandoned();
            }
            edits.extend(directory.entries.relocate(&path, migrations));
            let path = if moved {
                path_after_completed_migrations(&path, migrations)
            } else {
                path
            };
            Some((path, directory))
        })
        .collect();
    edits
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
