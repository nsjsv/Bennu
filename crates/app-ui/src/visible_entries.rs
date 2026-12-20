use std::collections::HashMap;
use std::path::{Path, PathBuf};

use file_core::DirectoryEntry;

use crate::model::{ExpandedDirectory, ExpandedDirectoryStatus};

mod list_entry_heights;
pub(crate) use list_entry_heights::ListEntryHeights;

#[derive(Debug, Clone, Copy)]
pub(crate) struct VisibleEntry<'a> {
    pub(crate) entry: &'a DirectoryEntry,
    pub(crate) depth: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VisibleEntryStatusRow {
    Error,
    Empty,
}

pub(crate) fn visible_entry_status_row(
    expanded: &ExpandedDirectory,
) -> Option<VisibleEntryStatusRow> {
    if !expanded.is_expanded && !expanded.is_collapsing {
        return None;
    }
    match &expanded.status {
        ExpandedDirectoryStatus::Loading => None,
        ExpandedDirectoryStatus::Error | ExpandedDirectoryStatus::AccessDenied => {
            Some(VisibleEntryStatusRow::Error)
        }
        ExpandedDirectoryStatus::Loaded | ExpandedDirectoryStatus::Refreshing
            if expanded.entries.is_empty() =>
        {
            Some(VisibleEntryStatusRow::Empty)
        }
        ExpandedDirectoryStatus::Loaded | ExpandedDirectoryStatus::Refreshing => None,
    }
}

pub(crate) fn entry_is_visible(
    path: &Path,
    entries: &[DirectoryEntry],
    expanded_directories: &HashMap<PathBuf, ExpandedDirectory>,
) -> bool {
    entries
        .iter()
        .any(|entry| visible_subtree_contains(path, entry, expanded_directories))
}

fn visible_subtree_contains(
    path: &Path,
    entry: &DirectoryEntry,
    expanded_directories: &HashMap<PathBuf, ExpandedDirectory>,
) -> bool {
    if entry.path() == path {
        return true;
    }
    let Some(expanded) = expanded_directories
        .get(entry.path())
        .filter(|expanded| expanded.is_expanded || expanded.is_collapsing)
    else {
        return false;
    };
    expanded.status.has_listing()
        && expanded
            .entries
            .iter()
            .any(|child| visible_subtree_contains(path, child, expanded_directories))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    use super::*;
    use crate::app::FileBrowser;
    use crate::model::BrowserPaneId;
    

    /// 移动键、Shift 范围走的那一串（行流里能选的行）。
    fn selectable(
        entries: Vec<DirectoryEntry>,
        expanded_directories: HashMap<PathBuf, ExpandedDirectory>,
    ) -> Vec<PathBuf> {
        let browser = browser_with(entries, expanded_directories);
        let pane = browser.pane_view(BrowserPaneId::PRIMARY).unwrap();
        let layout = crate::transfer_placeholder_view::list_row_layout(&browser, pane, 46.0);
        (0..layout.selectable_len())
            .filter_map(|position| layout.selectable_path(pane, position))
            .map(Path::to_path_buf)
            .collect()
    }

    fn browser_with(
        entries: Vec<DirectoryEntry>,
        expanded_directories: HashMap<PathBuf, ExpandedDirectory>,
    ) -> FileBrowser {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().location =
            crate::model::BrowserLocation::Directory(PathBuf::from("/workspace"));
        browser.tab_mut().entries = entries.into();
        browser.tab_mut().expanded_directories = expanded_directories;
        browser
    }

    fn test_entry(path: PathBuf, kind: FileKind) -> DirectoryEntry {
        DirectoryEntry::new(
            path,
            kind,
            EntryMetadata {
                len: 0,
                modified: None,
                ..EntryMetadata::default()
            },
            false,
        )
    }
    #[test]
    fn flat_list_range_slices_the_visible_rows() {
        let root = PathBuf::from("/workspace");
        let entries = (0..5)
            .map(|index| test_entry(root.join(format!("item-{index}")), FileKind::File))
            .collect::<Vec<_>>();
        let browser = browser_with(entries.clone(), HashMap::new());
        let pane = browser.pane_view(BrowserPaneId::PRIMARY).unwrap();
        let layout = crate::transfer_placeholder_view::list_row_layout(&browser, pane, 10.0);

        let range = layout.range_for_viewport(5.0, 30.0, 20.0, 0);
        assert_eq!(range.start, 2);
        assert_eq!(range.end, 5);
        assert_eq!(range.before_height, 20.0);
        assert_eq!(range.after_height, 0.0);
        let visible = layout
            .entries_in(pane, range.start..range.end)
            .map(|(_, visible)| visible.entry.path())
            .collect::<Vec<_>>();
        assert_eq!(
            visible,
            [entries[2].path(), entries[3].path(), entries[4].path()]
        );
    }

    fn expanded(entries: Vec<DirectoryEntry>, is_expanded: bool) -> ExpandedDirectory {
        ExpandedDirectory {
            entries: entries.into(),
            listing_source: None,
            status: ExpandedDirectoryStatus::Loaded,
            is_expanded,
            is_collapsing: false,
            animation_progress: 1.0,
            load_generation: 0,
            load_context: None,
            load_cancel: None,
            directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        }
    }

    #[test]
    fn visible_entries_include_root_rows() {
        let root = PathBuf::from("/workspace");
        let first = test_entry(root.join("a.txt"), FileKind::File);
        let second = test_entry(root.join("b.txt"), FileKind::File);
        let entries = vec![first.clone(), second.clone()];

        let paths = selectable(entries.clone(), HashMap::new());

        assert_eq!(paths, vec![first.path(), second.path()]);
    }

    #[test]
    fn collapsed_directory_hides_children() {
        let root = PathBuf::from("/workspace");
        let directory = test_entry(root.join("project"), FileKind::Directory);
        let child = test_entry(directory.path().join("main.rs"), FileKind::File);
        let entries = vec![directory.clone()];
        let expanded_directories =
            HashMap::from([(directory.path().to_path_buf(), expanded(vec![child], false))]);

        let paths = selectable(entries.clone(), expanded_directories.clone());

        assert_eq!(paths, vec![directory.path()]);
    }

    #[test]
    fn loading_directory_does_not_show_stale_children() {
        let root = PathBuf::from("/workspace");
        let directory = test_entry(root.join("project"), FileKind::Directory);
        let child = test_entry(directory.path().join("main.rs"), FileKind::File);
        let entries = vec![directory.clone()];
        let expanded_directories = HashMap::from([(
            directory.path().to_path_buf(),
            ExpandedDirectory {
                entries: vec![child].into(),
                listing_source: None,
                status: ExpandedDirectoryStatus::Loading,
                is_expanded: true,
                is_collapsing: false,
                animation_progress: 1.0,
                load_generation: 0,
                load_context: None,
                load_cancel: None,
                directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                    field: file_core::SortField::Name,
                    direction: file_core::SortDirection::Ascending,
                },
            },
        )]);

        let paths = selectable(entries.clone(), expanded_directories.clone());

        assert_eq!(paths, vec![directory.path()]);
    }

    #[test]
    fn loading_directory_does_not_expose_stale_visible_children() {
        let root = PathBuf::from("/workspace");
        let directory = test_entry(root.join("project"), FileKind::Directory);
        let child = test_entry(directory.path().join("main.rs"), FileKind::File);
        let entries = vec![directory.clone()];
        let expanded_directories = HashMap::from([(
            directory.path().to_path_buf(),
            ExpandedDirectory {
                entries: vec![child].into(),
                listing_source: None,
                status: ExpandedDirectoryStatus::Loading,
                is_expanded: true,
                is_collapsing: false,
                animation_progress: 1.0,
                load_generation: 0,
                load_context: None,
                load_cancel: None,
                directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                    field: file_core::SortField::Name,
                    direction: file_core::SortDirection::Ascending,
                },
            },
        )]);

        let browser = browser_with(entries, expanded_directories);

        assert!(browser.directory_listing(directory.path()).is_none());
    }

}
