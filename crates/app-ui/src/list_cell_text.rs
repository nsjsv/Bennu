//! 详细列表里名称以外各列写什么字。

use std::time::SystemTime;

use bennu_preview::formatting::{day_passed, entry_kind_label};
use file_core::{
    DirectoryEntry, DirectoryMetadataAvailability, EntryMetadata, FileKind, SortField,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::app::FileBrowser;
use crate::formatting::{format_file_size_compact, format_system_time, short_time};
use crate::model::{FilePropertiesPermissions, ListColumnKind};
use crate::search_result_text::location_text;

/// 名称那一列由两边各自画（图标、改名框），这里给的是它的字。
pub(crate) fn column_text(
    browser: &FileBrowser,
    entry: &DirectoryEntry,
    metadata: &EntryMetadata,
    kind: ListColumnKind,
) -> String {
    match kind {
        ListColumnKind::Name => entry.name().to_string_lossy().into_owned(),
        ListColumnKind::Location => location_text(entry.path(), &browser.home_dir),
        ListColumnKind::Modified => modified_text(metadata),
        ListColumnKind::Size => browser.list_directory_size_text(entry, metadata),
        ListColumnKind::Kind => entry_kind_label(entry),
        ListColumnKind::Owner => owner_text(metadata),
        ListColumnKind::Group => group_text(metadata),
        ListColumnKind::Permissions => permissions_text(metadata),
        ListColumnKind::Accessed => accessed_text(metadata),
        ListColumnKind::Created => created_text(metadata),
        ListColumnKind::Changed => changed_text(metadata),
        ListColumnKind::Tags => tags_text(entry),
    }
}

/// 照 `field` 排着，拖滚动条拖到 `entry` 那里时说到哪了：名字的头一个字、多大、什么类型、哪一天。文件夹没有大小，说是
/// 文件夹；还没读到的不说。
pub(crate) fn place_in_order(entry: &DirectoryEntry, field: SortField) -> Option<String> {
    let metadata = entry.metadata();
    let read = metadata.filesystem_availability == DirectoryMetadataAvailability::Complete;
    let day = |time: Option<SystemTime>| time.filter(|_| read).map(day_passed);
    match field {
        SortField::Name => {
            let name = entry.name().to_string_lossy();
            name.graphemes(true).next().map(str::to_uppercase)
        }
        SortField::Size if entry.kind() == FileKind::Directory => Some(tr!("Folder")),
        SortField::Size => read.then(|| format_file_size_compact(metadata.len)),
        SortField::Kind => Some(entry_kind_label(entry)),
        SortField::Modified => day(metadata.modified),
        SortField::Changed => day(metadata.changed),
    }
}

/// 时间那几列写的是短的（「昨天 21:00」），停一会儿看到的是全的；别的列、没有时间的没有。
pub(crate) fn whole_time(metadata: &EntryMetadata, kind: ListColumnKind) -> Option<String> {
    let time = match kind {
        ListColumnKind::Modified => metadata.modified,
        ListColumnKind::Accessed => metadata.accessed,
        ListColumnKind::Created => metadata.created,
        ListColumnKind::Changed => metadata.changed,
        ListColumnKind::Name
        | ListColumnKind::Location
        | ListColumnKind::Size
        | ListColumnKind::Kind
        | ListColumnKind::Owner
        | ListColumnKind::Group
        | ListColumnKind::Permissions
        | ListColumnKind::Tags => None,
    };
    time.map(format_system_time)
}

/// 还没读到时先空着，读到了就有。
fn tags_text(entry: &DirectoryEntry) -> String {
    entry
        .tags()
        .map_or_else(String::new, crate::tags::tag_names_text)
}

fn modified_text(metadata: &EntryMetadata) -> String {
    if metadata.filesystem_availability != DirectoryMetadataAvailability::Complete {
        return "-".to_owned();
    }
    timestamp_text(metadata.modified)
}

fn owner_text(metadata: &EntryMetadata) -> String {
    if metadata.identity_names_availability != DirectoryMetadataAvailability::Complete {
        return "-".to_owned();
    }
    metadata
        .owner_name
        .clone()
        .unwrap_or_else(|| "-".to_owned())
}

fn group_text(metadata: &EntryMetadata) -> String {
    if metadata.identity_names_availability != DirectoryMetadataAvailability::Complete {
        return "-".to_owned();
    }
    metadata
        .group_name
        .clone()
        .unwrap_or_else(|| "-".to_owned())
}

fn permissions_text(metadata: &EntryMetadata) -> String {
    if metadata.filesystem_availability != DirectoryMetadataAvailability::Complete {
        return "-".to_owned();
    }
    metadata
        .permissions_mode
        .map(FilePropertiesPermissions::from_mode)
        .map(|permissions| {
            format!(
                "{} ({})",
                permissions.symbolic_string(),
                permissions.octal_string()
            )
        })
        .unwrap_or_else(|| "-".to_owned())
}

fn accessed_text(metadata: &EntryMetadata) -> String {
    if metadata.filesystem_availability != DirectoryMetadataAvailability::Complete {
        return "-".to_owned();
    }
    timestamp_text(metadata.accessed)
}

fn created_text(metadata: &EntryMetadata) -> String {
    if metadata.filesystem_availability != DirectoryMetadataAvailability::Complete {
        return "-".to_owned();
    }
    timestamp_text(metadata.created)
}

fn changed_text(metadata: &EntryMetadata) -> String {
    if metadata.filesystem_availability != DirectoryMetadataAvailability::Complete {
        return "-".to_owned();
    }
    timestamp_text(metadata.changed)
}

fn timestamp_text(value: Option<std::time::SystemTime>) -> String {
    value.map(short_time).unwrap_or_else(|| "-".to_owned())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    use super::*;

    fn test_entry(metadata: EntryMetadata) -> DirectoryEntry {
        DirectoryEntry::new(
            PathBuf::from("/workspace/report.txt"),
            FileKind::File,
            metadata,
            false,
        )
    }

    #[test]
    fn new_metadata_columns_render_placeholder_when_metadata_is_missing() {
        let entry = test_entry(EntryMetadata::default());

        assert_eq!(owner_text(&entry.metadata()), "-");
        assert_eq!(group_text(&entry.metadata()), "-");
        assert_eq!(permissions_text(&entry.metadata()), "-");
        assert_eq!(accessed_text(&entry.metadata()), "-");
        assert_eq!(created_text(&entry.metadata()), "-");
        assert_eq!(changed_text(&entry.metadata()), "-");
    }

    #[test]
    fn permissions_column_formats_symbolic_and_octal_mode() {
        let entry = test_entry(EntryMetadata {
            permissions_mode: Some(0o755),
            ..EntryMetadata::default()
        });

        assert_eq!(permissions_text(&entry.metadata()), "rwxr-xr-x (0755)");
    }
}
