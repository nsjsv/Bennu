use crate::task::Task;

use super::FileBrowser;
use crate::model::{BrowserPaneId, ListColumnKind, Message};

impl FileBrowser {
    /// 点表头排序。搜索结果的顺序属于那次搜索，只改它、对全部结果重搜；文件夹改全局排序。
    pub(super) fn select_list_sort_column(
        &mut self,
        pane_id: BrowserPaneId,
        column: ListColumnKind,
    ) -> Task<Message> {
        if let Some(session_id) = self.pane_search_session(pane_id) {
            return self.sort_search_by_column(session_id, column);
        }
        let before_sort = self.user_config.list_view_preferences.sort();
        self.user_config
            .list_view_preferences
            .select_sort_column(column);
        let after_sort = self.user_config.list_view_preferences.sort();
        if before_sort == after_sort {
            return Task::none();
        }

        self.options.sort_field = after_sort.field;
        self.options.sort_direction = after_sort.direction;
        Task::batch([
            self.persist_user_preferences_command(),
            self.relist_visible_panes(),
        ])
    }

    pub(super) fn toggle_list_column_visibility(
        &mut self,
        column: ListColumnKind,
    ) -> Task<Message> {
        let before_sort = self.user_config.list_view_preferences.sort();
        let visible = self
            .user_config
            .list_view_preferences
            .columns()
            .iter()
            .find(|config| config.kind == column)
            .map_or(true, |config| !config.visible);
        self.user_config
            .list_view_preferences
            .set_column_visible(column, visible);
        let after_sort = self.user_config.list_view_preferences.sort();
        self.options.sort_field = after_sort.field;
        self.options.sort_direction = after_sort.direction;
        if before_sort == after_sort {
            self.persist_user_preferences_command()
        } else {
            Task::batch([
                self.persist_user_preferences_command(),
                self.relist_visible_panes(),
            ])
        }
    }

    /// 拖列头换先后：`column` 挪到 `next` 前面，后面没有显示着的列了就挪到最后。
    pub(super) fn move_list_column(
        &mut self,
        column: ListColumnKind,
        next: Option<ListColumnKind>,
    ) -> Task<Message> {
        self.user_config
            .list_view_preferences
            .move_column_before(column, next);
        self.persist_user_preferences_command()
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use file_core::{DirectoryEntry, EntryMetadata, FileKind, SortDirection, SortField};

    use super::*;
    use crate::config;
    use crate::model::BrowserLocation;
    use crate::model::{
        BrowserPane, BrowserPaneLayout, BrowserTab, BrowserViewMode, ExpandedDirectory,
        ExpandedDirectoryStatus, ListDirectorySummary, SplitAxis,
    };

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

    fn loaded_directory(entries: Vec<DirectoryEntry>) -> ExpandedDirectory {
        ExpandedDirectory {
            entries: entries.into(),
            listing_source: None,
            status: ExpandedDirectoryStatus::Loaded,
            is_expanded: true,
            is_collapsing: false,
            animation_progress: 1.0,
            load_generation: 0,
            load_cancel: None,
            directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        }
    }

    fn pane_from_tab_for_test(pane_id: BrowserPaneId, mut tab: BrowserTab) -> BrowserPane {
        tab.directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
        BrowserPane::new(pane_id, tab)
    }

    fn remember_summary(browser: &mut FileBrowser, path: &Path, count: usize, size: u64) {
        browser
            .list_directory_summary_cache
            .remember_direct_child_count(path.to_path_buf(), count);
        let request = browser
            .list_directory_summary_cache
            .start_request(path.to_path_buf(), true)
            .expect("recursive request");
        assert!(browser.list_directory_summary_cache.store_summary(
            &request,
            ListDirectorySummary {
                direct_child_count: count,
                recursive_total_size: Some(crate::model::RecursiveTotalSize {
                    bytes: size,
                    complete: true,
                }),
            }
        ));
    }

    #[test]
    fn selecting_list_sort_column_updates_scan_options() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        drop(browser.select_list_sort_column(BrowserPaneId::PRIMARY, ListColumnKind::Size));

        assert_eq!(browser.options.sort_field, SortField::Size);
        assert_eq!(browser.options.sort_direction, SortDirection::Ascending);

        drop(browser.select_list_sort_column(BrowserPaneId::PRIMARY, ListColumnKind::Size));

        assert_eq!(browser.options.sort_field, SortField::Size);
        assert_eq!(browser.options.sort_direction, SortDirection::Descending);
    }

    #[test]
    fn hiding_current_list_sort_column_updates_scan_options() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        drop(browser.select_list_sort_column(BrowserPaneId::PRIMARY, ListColumnKind::Size));
        drop(browser.toggle_list_column_visibility(ListColumnKind::Size));

        assert_eq!(browser.options.sort_field, SortField::Name);
        assert_eq!(browser.options.sort_direction, SortDirection::Ascending);
    }

    #[test]
    fn selecting_list_sort_column_reloads_visible_panes_without_invalidating_directory_summaries() {
        let active_root = PathBuf::from("/workspace/active");
        let active_dir = active_root.join("project");
        let active_child = active_dir.join("src");
        let inactive_root = PathBuf::from("/workspace/inactive");
        let inactive_dir = inactive_root.join("docs");
        let inactive_child = inactive_dir.join("guides");
        let (mut browser, _) = FileBrowser::new(config::default_user_config());

        let mut active_tab = BrowserTab::directory(0, active_root);
        active_tab.choose_view_mode(BrowserViewMode::List);
        active_tab.entries = vec![test_entry(active_dir.clone(), FileKind::Directory)].into();
        active_tab.expanded_directories.insert(
            active_dir.clone(),
            loaded_directory(vec![test_entry(active_child.clone(), FileKind::Directory)]),
        );

        let mut inactive_tab = BrowserTab::directory(1, inactive_root);
        inactive_tab.choose_view_mode(BrowserViewMode::List);
        inactive_tab.entries = vec![test_entry(inactive_dir.clone(), FileKind::Directory)].into();
        inactive_tab.expanded_directories.insert(
            inactive_dir.clone(),
            loaded_directory(vec![test_entry(
                inactive_child.clone(),
                FileKind::Directory,
            )]),
        );

        browser.pane_layout = BrowserPaneLayout::Split {
            axis: SplitAxis::Horizontal,
            first: BrowserPaneId::PRIMARY,
            second: BrowserPaneId(1),
            active: BrowserPaneId::PRIMARY,
            first_portion: 500,
        };
        browser.panes = vec![
            pane_from_tab_for_test(BrowserPaneId::PRIMARY, active_tab),
            pane_from_tab_for_test(BrowserPaneId(1), inactive_tab),
        ];

        for (path, count, size) in [
            (&active_dir, 2usize, 2048u64),
            (&active_child, 1usize, 1024u64),
            (&inactive_dir, 3usize, 4096u64),
            (&inactive_child, 2usize, 512u64),
        ] {
            remember_summary(&mut browser, path, count, size);
        }

        drop(browser.select_list_sort_column(BrowserPaneId::PRIMARY, ListColumnKind::Size));

        assert_eq!(browser.options.sort_field, SortField::Size);
        assert_eq!(browser.options.sort_direction, SortDirection::Ascending);
        assert_eq!(browser.pane().directory_load_generation, 1);
        assert!(browser.tab().directory_collection_phase.scan_in_flight());
        assert_eq!(
            browser
                .tab()
                .expanded_directories
                .get(&active_dir)
                .expect("active expanded directory")
                .load_generation,
            1
        );
        assert!(browser
            .tab()
            .expanded_directories
            .get(&active_dir)
            .expect("active expanded directory")
            .status
            .scan_in_flight());

        let inactive_pane = browser.pane_by_id(BrowserPaneId(1)).expect("inactive pane");
        assert_eq!(inactive_pane.directory_load_generation, 1);
        assert!(inactive_pane
            .tab()
            .directory_collection_phase
            .scan_in_flight());
        assert_eq!(
            inactive_pane
                .tab()
                .expanded_directories
                .get(&inactive_dir)
                .expect("inactive expanded directory")
                .load_generation,
            1
        );
        assert!(inactive_pane
            .tab()
            .expanded_directories
            .get(&inactive_dir)
            .expect("inactive expanded directory")
            .status
            .scan_in_flight());

        for path in [&active_dir, &active_child, &inactive_dir, &inactive_child] {
            assert!(
                browser
                    .list_directory_summary_cache
                    .summary_for_path(path)
                    .is_some(),
                "expected cached summary for {} to survive sort reload",
                path.display()
            );
        }
    }

    #[test]
    fn hiding_current_list_sort_column_preserves_directory_summaries() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let root = PathBuf::from("/workspace");
        let directory = root.join("project");

        browser.tab_mut().location = BrowserLocation::Directory(root);
        browser.tab_mut().choose_view_mode(BrowserViewMode::List);
        browser.tab_mut().directory_collection_phase =
            crate::model::DirectoryCollectionPhase::Ready;
        browser.tab_mut().entries = vec![test_entry(directory.clone(), FileKind::Directory)].into();
        remember_summary(&mut browser, &directory, 2, 2048);

        drop(browser.select_list_sort_column(BrowserPaneId::PRIMARY, ListColumnKind::Size));
        drop(browser.toggle_list_column_visibility(ListColumnKind::Size));

        assert_eq!(browser.options.sort_field, SortField::Name);
        assert_eq!(browser.options.sort_direction, SortDirection::Ascending);
        assert!(browser
            .list_directory_summary_cache
            .summary_for_path(&directory)
            .is_some());
    }
}
