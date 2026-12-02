//! 一条搜索命中当作普通目录条目：主程序的搜索结果和选择窗的搜索结果同一种转法。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use file_core::{DirectoryEntry, DirectoryMetadataAvailability, EntryMetadata, FileKind};

use crate::model::{SearchFileKind, SearchHit};

impl SearchHit {
    /// 大小、时间、标签来自索引；属主、权限索引里没有，标为拿不到。
    pub fn directory_entry(&self) -> DirectoryEntry {
        let kind = match self.kind {
            SearchFileKind::Directory => FileKind::Directory,
            SearchFileKind::File => FileKind::File,
            SearchFileKind::Symlink => FileKind::Symlink,
            SearchFileKind::Other => FileKind::Other,
        };
        let is_hidden = self
            .path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));
        DirectoryEntry::new(
            self.path.clone(),
            kind,
            EntryMetadata {
                filesystem_availability: DirectoryMetadataAvailability::Complete,
                identity_names_availability: DirectoryMetadataAvailability::Unavailable,
                len: self.size,
                modified: self.modified_ms.map(system_time_from_ms),
                accessed: self.accessed_ms.map(system_time_from_ms),
                created: self.created_ms.map(system_time_from_ms),
                ..EntryMetadata::default()
            },
            is_hidden,
            kind == FileKind::Symlink,
            false,
        )
        .with_tags(self.tags.clone())
    }
}

fn system_time_from_ms(milliseconds: i64) -> SystemTime {
    match u64::try_from(milliseconds) {
        Ok(after) => UNIX_EPOCH + Duration::from_millis(after),
        Err(_) => UNIX_EPOCH - Duration::from_millis(milliseconds.unsigned_abs()),
    }
}
