//! 详细列表里名称以外各列写什么字。

use std::time::SystemTime;

use bennu_preview::formatting::{day_passed, entry_kind_label};
use file_core::{
    DirectoryEntry, DirectoryMetadataAvailability, EntryMetadata, FileKind, SortField,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::app::FileBrowser;
use crate::formatting::{format_file_size, format_system_time, short_time};
use crate::model::{FilePropertiesPermissions, ListColumnKind};
use crate::search_result_text::location_text;

/// 名称那一列由两边各自画（图标、改名框），这里给的是它的字。还没读到的没有，读不到的是一横。
pub(crate) fn column_text(
    browser: &FileBrowser,
    entry: &DirectoryEntry,
    metadata: &EntryMetadata,
    kind: ListColumnKind,
) -> Option<String> {
    let known = |written: Option<String>| Some(written.unwrap_or_else(|| "-".to_owned()));
    let read = |written: Option<String>| {
        let written = known(written);
        written
            .filter(|_| metadata.filesystem_availability != DirectoryMetadataAvailability::Pending)
    };
    let named = |name: &Option<String>| {
        let names = metadata.identity_names_availability;
        known(name.clone()).filter(|_| names != DirectoryMetadataAvailability::Pending)
    };
    match kind {
        ListColumnKind::Name => known(Some(entry.name().to_string_lossy().into_owned())),
        ListColumnKind::Location => known(Some(location_text(entry.path(), &browser.home_dir))),
        ListColumnKind::Modified => read(metadata.modified.map(short_time)),
        ListColumnKind::Size if entry.kind() == FileKind::Directory => {
            browser.folder_size_text(entry.path())
        }
        ListColumnKind::Size => {
            let whole = metadata.filesystem_availability == DirectoryMetadataAvailability::Complete;
            read(whole.then(|| format_file_size(metadata.len)))
        }
        ListColumnKind::Kind => known(Some(entry_kind_label(entry))),
        ListColumnKind::Owner => named(&metadata.owner_name),
        ListColumnKind::Group => named(&metadata.group_name),
        ListColumnKind::Permissions => read(metadata.permissions_mode.map(permissions_text)),
        ListColumnKind::Accessed => read(metadata.accessed.map(short_time)),
        ListColumnKind::Created => read(metadata.created.map(short_time)),
        ListColumnKind::Changed => read(metadata.changed.map(short_time)),
        ListColumnKind::Tags => entry.tags().map(crate::tags::tag_names_text),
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
        SortField::Size => read.then(|| format_file_size(metadata.len)),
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

fn permissions_text(mode: u32) -> String {
    let permissions = FilePropertiesPermissions::from_mode(mode);
    format!(
        "{} ({})",
        permissions.symbolic_string(),
        permissions.octal_string()
    )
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

    /// 还没读到的先不说；读到了没有的、读不到的写一横。
    #[test]
    fn a_column_is_empty_until_it_is_read_and_a_dash_when_there_is_nothing() {
        let (browser, _) = FileBrowser::new(crate::config::default_user_config());
        let columns = [
            ListColumnKind::Modified,
            ListColumnKind::Size,
            ListColumnKind::Owner,
            ListColumnKind::Group,
            ListColumnKind::Permissions,
            ListColumnKind::Accessed,
            ListColumnKind::Created,
            ListColumnKind::Changed,
        ];
        let written = |metadata: EntryMetadata, kind| {
            let entry = test_entry(metadata);
            column_text(&browser, &entry, &entry.metadata(), kind)
        };
        let all = |availability| EntryMetadata {
            filesystem_availability: availability,
            identity_names_availability: availability,
            ..EntryMetadata::default()
        };
        for kind in columns {
            let unread = written(all(DirectoryMetadataAvailability::Pending), kind);
            assert_eq!(unread, None, "{kind:?}");
            let dash = written(all(DirectoryMetadataAvailability::Unavailable), kind);
            assert_eq!(dash.as_deref(), Some("-"), "{kind:?}");
        }
    }

    #[test]
    fn permissions_column_formats_symbolic_and_octal_mode() {
        assert_eq!(permissions_text(0o755), "rwxr-xr-x (0755)");
    }
}
