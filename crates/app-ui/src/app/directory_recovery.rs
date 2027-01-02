use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::task::Task;

use super::global_error::GlobalErrorSource;
use super::FileBrowser;
use crate::commands::load_directory_command;
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserViewMode, DirectoryCollectionPhase,
    DirectoryLoadFailure, DirectoryLoadRequest, Message, NavigationMode, ReadFailureReason,
};

/// 展开进不去的文件夹时的提示：说清怎么进去。
pub(super) fn access_denied_hint(directory: &Path) -> String {
    let name = directory
        .file_name()
        .unwrap_or(directory.as_os_str())
        .to_string_lossy();
    tr!(
        "No permission to open “%1”. Right-click it to open it as administrator.",
        name
    )
}

impl FileBrowser {
    pub(super) fn accept_directory_load_failure(
        &mut self,
        request: DirectoryLoadRequest,
        failure: DirectoryLoadFailure,
    ) -> Task<Message> {
        if !self.directory_load_is_current(&request) {
            return Task::none();
        }

        match failure {
            DirectoryLoadFailure::DirectoryUnavailable { message } => {
                self.recover_unavailable_directory(request, message)
            }
            DirectoryLoadFailure::AccessDenied => {
                self.finish_failed_directory_load(request.pane_id);
                if let Some(pane) = self.pane_by_id_mut(request.pane_id) {
                    pane.tab_mut()
                        .fail_to_read_here(ReadFailureReason::PermissionDenied);
                }
                if request.pane_id == self.active_pane_id() {
                    self.ask_to_open_as_administrator(
                        request.path,
                        ReadFailureReason::PermissionDenied,
                    );
                }
                Task::none()
            }
            DirectoryLoadFailure::ReadFailed { message } => {
                self.finish_failed_directory_load(request.pane_id);
                let pane = self.pane_by_id_mut(request.pane_id);
                let tab = pane.expect("刚看过它正读着").tab_mut();
                // 一项都没有的地方把原因写在正中：只弹一条，消失以后看着像是空的。重读没读成的，原来列着的留着。
                if tab.entries.is_empty() {
                    tab.fail_to_read_here(ReadFailureReason::Unreadable(message));
                } else {
                    self.show_global_error_from(GlobalErrorSource::DirectoryLoad, message);
                }
                Task::none()
            }
        }
    }

    /// 目录消失：退回最近的存活上级。盘的挂载点自己没了就是盘没了，不是里面的哪个文件夹被删了：上级只是放挂载点的
    /// 空文件夹，回主目录。
    fn recover_unavailable_directory(
        &mut self,
        request: DirectoryLoadRequest,
        unavailable_message: String,
    ) -> Task<Message> {
        let Some(parent_directory) = request.path.parent().map(ToOwned::to_owned) else {
            self.finish_failed_directory_load(request.pane_id);
            self.show_global_error_from(GlobalErrorSource::DirectoryLoad, unavailable_message);
            return Task::none();
        };
        let landing = match self.listed_mounts().contains(&request.path) {
            true => self.home_dir.clone(),
            false => parent_directory,
        };
        self.leave_unavailable_directory(request.pane_id, &request.path, landing)
    }

    /// 侧栏里的盘、网络位置现在都挂在哪。
    pub(super) fn listed_mounts(&self) -> HashSet<PathBuf> {
        let disks = self.sidebar_devices.devices.iter();
        let disks = disks.flat_map(|device| device.mount_points.iter().cloned());
        let connections = self.network_connections.entries.iter();
        let connections = connections.filter_map(|entry| entry.mount_path().map(PathBuf::from));
        disks.chain(connections).collect()
    }

    /// `before` 里挂着、现在没挂着的，看着它们的标签都回主目录。挂载点有的跟着没了，有的留下底下的空文件夹：停在那里
    /// 像是文件全丢了。
    pub(super) fn leave_lost_mounts(&mut self, before: HashSet<PathBuf>) -> Task<Message> {
        let mounted = self.listed_mounts();
        let mut left = Vec::new();
        for lost in before.difference(&mounted) {
            let home = self.home_dir.clone();
            let arrival = BrowserLocation::Directory(home.clone());
            let view_mode = self.view_mode_on_arrival(&arrival);
            for pane in &mut self.panes {
                let shown = pane.active_tab_id;
                for tab in pane.tabs.iter_mut().filter(|tab| tab.id != shown) {
                    if tab.lies_in(lost) {
                        tab.leave_unavailable_directory(lost, home.clone(), view_mode);
                    }
                }
            }
            let panes = self.panes.iter().filter(|pane| pane.tab().lies_in(lost));
            for pane in panes.map(|pane| pane.id).collect::<Vec<_>>() {
                left.push(self.leave_unavailable_directory(pane, lost, home.clone()));
            }
        }
        Task::batch(left)
    }

    /// 活动窗格走完整导航（清交互上下文、地址栏同步），其它窗格只换自己标签的目录并重新加载。
    fn leave_unavailable_directory(
        &mut self,
        pane_id: BrowserPaneId,
        unavailable_directory: &Path,
        landing: PathBuf,
    ) -> Task<Message> {
        if pane_id == self.active_pane_id() {
            self.tab_mut()
                .forget_history_into(unavailable_directory, &landing);
            return self.navigate_to(landing, NavigationMode::KeepHistory);
        }

        let arrival = BrowserLocation::Directory(landing.clone());
        let view_mode = self.view_mode_on_arrival(&arrival);
        self.pane_by_id_mut(pane_id)
            .expect("it was just looked at")
            .leave_unavailable_directory(unavailable_directory, landing.clone(), view_mode);
        self.follow_terminal_panel_directory();
        let options = self.listing_options(pane_id, &landing);
        let (request, cancellation) = self.begin_directory_load(pane_id, landing);
        Task::batch([
            load_directory_command(
                request,
                options,
                cancellation,
                None,
                self.root_groups_request(pane_id),
            ),
            self.request_browser_session_save(),
        ])
    }

    fn finish_failed_directory_load(&mut self, pane_id: BrowserPaneId) {
        let Some(pane) = self.pane_by_id_mut(pane_id) else {
            return;
        };
        pane.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Ready;
        pane.directory_load_cancel = None;
    }

    pub(super) fn accept_expanded_directory_load_failure(
        &mut self,
        pane_id: BrowserPaneId,
        unavailable_directory: &Path,
        failure: DirectoryLoadFailure,
    ) {
        match failure {
            DirectoryLoadFailure::DirectoryUnavailable { .. } => {
                self.discard_unavailable_expanded_directory(pane_id, unavailable_directory);
            }
            // 分栏里这一栏自己说明、给按钮；列表、图标里展开的没地方说，提示一句。
            DirectoryLoadFailure::AccessDenied => {
                let in_columns = self
                    .pane_by_id(pane_id)
                    .is_some_and(|pane| pane.tab().view_mode() == BrowserViewMode::Columns);
                if !in_columns {
                    self.show_global_error_from(
                        GlobalErrorSource::DirectoryLoad,
                        access_denied_hint(unavailable_directory),
                    );
                }
            }
            DirectoryLoadFailure::ReadFailed { message } => {
                self.show_global_error_from(GlobalErrorSource::DirectoryLoad, message)
            }
        }
    }

    fn discard_unavailable_expanded_directory(
        &mut self,
        pane_id: BrowserPaneId,
        unavailable_directory: &Path,
    ) {
        if let Some(pane) = self.pane_by_id_mut(pane_id) {
            pane.discard_unavailable_directory_subtree(unavailable_directory);
        }
    }
}

#[cfg(test)]
mod tests {
    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    use super::*;
    use crate::app::global_error::{recorded_global_error_count, reset_recorded_global_errors};
    use crate::config;
    use crate::model::HistoryEntry;
    use crate::model::{BrowserPane, BrowserTab, ExpandedDirectory, ExpandedDirectoryStatus};
    use crate::thumbnail_cache::ColumnViewport;

    #[test]
    fn unavailable_active_directory_recovers_to_parent_without_global_error() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let parent_directory = PathBuf::from("/workspace/project");
        let unavailable_directory = parent_directory.join("removed");
        browser.tab_mut().location = BrowserLocation::Directory(unavailable_directory.clone());
        browser.pane_mut().directory_load_generation = 7;
        browser.pane_mut().directory_load_cancel = Some(tokio_util::sync::CancellationToken::new());
        browser.tab_mut().directory_collection_phase =
            crate::model::DirectoryCollectionPhase::Discovering;
        browser.tab_mut().back_stack = vec![
            HistoryEntry::Directory(parent_directory.clone()),
            HistoryEntry::Directory(unavailable_directory.join("older-child")),
        ];
        browser.tab_mut().forward_stack = vec![HistoryEntry::Directory(
            unavailable_directory.join("newer-child"),
        )];
        reset_recorded_global_errors();

        drop(browser.accept_directory_load_failure(
            DirectoryLoadRequest {
                pane_id: BrowserPaneId::PRIMARY,
                path: unavailable_directory.clone(),
                generation: 7,
            },
            unavailable_failure(&unavailable_directory),
        ));

        assert_eq!(
            browser.tab().current_directory().unwrap(),
            parent_directory.clone()
        );
        assert!(browser.tab().directory_collection_phase.is_discovering());
        assert_eq!(browser.pane().directory_load_generation, 8);
        assert_eq!(browser.current_error(), None);
        assert_eq!(recorded_global_error_count(), 0);
        assert!(browser.tab().back_stack.is_empty());
        assert!(browser.tab().forward_stack.is_empty());
    }

    #[test]
    fn consecutive_unavailable_directories_recover_to_the_first_available_ancestor() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let available_ancestor = PathBuf::from("/workspace");
        let unavailable_parent = available_ancestor.join("project");
        let unavailable_directory = unavailable_parent.join("removed");
        browser.tab_mut().location = BrowserLocation::Directory(unavailable_directory.clone());
        browser.pane_mut().directory_load_generation = 7;
        browser.tab_mut().directory_collection_phase =
            crate::model::DirectoryCollectionPhase::Discovering;
        reset_recorded_global_errors();

        drop(browser.accept_directory_load_failure(
            DirectoryLoadRequest {
                pane_id: BrowserPaneId::PRIMARY,
                path: unavailable_directory.clone(),
                generation: 7,
            },
            unavailable_failure(&unavailable_directory),
        ));
        assert_eq!(
            browser.tab().current_directory().unwrap(),
            unavailable_parent.clone()
        );
        assert_eq!(browser.pane().directory_load_generation, 8);

        drop(browser.accept_directory_load_failure(
            DirectoryLoadRequest {
                pane_id: BrowserPaneId::PRIMARY,
                path: unavailable_parent.clone(),
                generation: 8,
            },
            unavailable_failure(&unavailable_parent),
        ));

        assert_eq!(
            browser.tab().current_directory().unwrap(),
            available_ancestor
        );
        assert_eq!(browser.pane().directory_load_generation, 9);
        assert!(browser.tab().directory_collection_phase.is_discovering());
        assert_eq!(browser.current_error(), None);
        assert_eq!(recorded_global_error_count(), 0);
    }

    /// 设备列表还没跟上时挂载点先没了：上一级只是放挂载点的空文件夹，不停在那里。
    #[test]
    fn a_mount_point_that_is_gone_recovers_to_home() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let [home, stick] = ["/home/me", "/run/media/me/USB"].map(PathBuf::from);
        browser.home_dir = home.clone();
        browser.sidebar_devices.devices = vec![crate::sidebar_devices::SidebarDeviceEntry {
            id: desktop_linux::StorageDeviceId::new("sdb1"),
            uuid: None,
            label: "USB".to_owned(),
            detail: None,
            size_bytes: 8,
            mount_points: vec![stick.clone()],
            access: desktop_linux::StorageDeviceAccess::LocalFilesystem,
            locked: false,
            can_mount: true,
            can_unmount: true,
            removal: None,
        }];
        browser.tab_mut().location = BrowserLocation::Directory(stick.clone());
        browser.pane_mut().directory_load_generation = 7;

        drop(browser.accept_directory_load_failure(
            DirectoryLoadRequest {
                pane_id: BrowserPaneId::PRIMARY,
                path: stick.clone(),
                generation: 7,
            },
            unavailable_failure(&stick),
        ));

        assert_eq!(browser.tab().current_directory(), Some(home.as_path()));
    }

    #[test]
    fn stale_unavailable_directory_failure_does_not_change_navigation_state() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let current_directory = PathBuf::from("/workspace/current");
        let stale_directory = PathBuf::from("/workspace/stale");
        browser.tab_mut().location = BrowserLocation::Directory(current_directory.clone());
        browser.pane_mut().directory_load_generation = 9;
        browser.tab_mut().directory_collection_phase =
            crate::model::DirectoryCollectionPhase::Discovering;
        reset_recorded_global_errors();

        drop(browser.accept_directory_load_failure(
            DirectoryLoadRequest {
                pane_id: BrowserPaneId::PRIMARY,
                path: stale_directory.clone(),
                generation: 8,
            },
            unavailable_failure(&stale_directory),
        ));

        assert_eq!(
            browser.tab().current_directory().unwrap(),
            current_directory
        );
        assert_eq!(browser.pane().directory_load_generation, 9);
        assert!(browser.tab().directory_collection_phase.is_discovering());
        assert_eq!(browser.current_error(), None);
        assert_eq!(recorded_global_error_count(), 0);
    }

    #[test]
    fn unavailable_inactive_directory_recovers_its_own_pane() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let inactive_pane_id = BrowserPaneId(9);
        let parent_directory = PathBuf::from("/workspace/secondary");
        let unavailable_directory = parent_directory.join("removed");
        let mut inactive_pane = BrowserPane::new(
            inactive_pane_id,
            BrowserTab::directory(0, unavailable_directory.clone()),
        );
        inactive_pane.directory_load_generation = 12;
        browser.panes.push(inactive_pane);
        reset_recorded_global_errors();

        drop(browser.accept_directory_load_failure(
            DirectoryLoadRequest {
                pane_id: inactive_pane_id,
                path: unavailable_directory.clone(),
                generation: 12,
            },
            unavailable_failure(&unavailable_directory),
        ));

        let recovered_pane = browser.pane_by_id(inactive_pane_id).expect("inactive pane");
        assert_eq!(
            recovered_pane.tab().current_directory().unwrap(),
            parent_directory
        );
        assert!(recovered_pane
            .tab()
            .directory_collection_phase
            .is_discovering());
        assert_eq!(recovered_pane.directory_load_generation, 13);
        assert_eq!(browser.current_error(), None);
        assert_eq!(recorded_global_error_count(), 0);
    }

    #[test]
    fn unavailable_root_child_closes_its_column_chain_without_global_error() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let root_directory = PathBuf::from("/workspace");
        let unavailable_directory = root_directory.join("removed");
        let unavailable_child = unavailable_directory.join("child");
        let remaining_entry = root_directory.join("remaining.txt");
        browser.tab_mut().location = BrowserLocation::Directory(root_directory.clone());
        browser.tab_mut().deepest_open_column_directory = Some(unavailable_child.clone());
        browser.tab_mut().entries = vec![
            test_entry(unavailable_directory.clone(), FileKind::Directory),
            test_entry(remaining_entry.clone(), FileKind::File),
        ]
        .into();
        browser
            .tab_mut()
            .expanded_directories
            .insert(unavailable_directory.clone(), loading_expanded_directory(4));
        browser
            .tab_mut()
            .expanded_directories
            .insert(unavailable_child.clone(), loading_expanded_directory(2));
        reset_recorded_global_errors();

        drop(browser.accept_complete_expanded_directory_fixture(
            crate::model::ExpandedDirectoryLoadRequest {
                pane_id: BrowserPaneId::PRIMARY,
                path: unavailable_directory.clone(),
                generation: 4,
            },
            Err(unavailable_failure(&unavailable_directory)),
        ));

        assert_eq!(
            browser
                .tab()
                .entries
                .iter()
                .map(|entry| entry.path().to_path_buf())
                .collect::<Vec<_>>(),
            vec![remaining_entry]
        );
        assert!(browser
            .tab()
            .expanded_directories
            .keys()
            .all(|path| !path.starts_with(&unavailable_directory)));
        assert_eq!(browser.tab().deepest_open_column_directory, None);
        assert_eq!(
            crate::three_column_view::column_directories(&browser),
            vec![root_directory]
        );
        assert_eq!(browser.current_error(), None);
        assert_eq!(recorded_global_error_count(), 0);
    }

    #[test]
    fn unavailable_middle_column_preserves_ancestor_columns_and_cleans_descendants() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let root_directory = PathBuf::from("/workspace");
        let ancestor_directory = root_directory.join("A");
        let unavailable_directory = ancestor_directory.join("B");
        let unavailable_child = unavailable_directory.join("C");
        let remaining_selection = root_directory.join("remaining.txt");
        browser.tab_mut().location = BrowserLocation::Directory(root_directory.clone());
        browser.tab_mut().deepest_open_column_directory = Some(unavailable_child.clone());
        browser.tab_mut().selected = Some(unavailable_child.clone());
        browser
            .tab_mut()
            .selected_paths
            .extend([unavailable_child.clone(), remaining_selection.clone()]);
        browser.tab_mut().selection_anchor = Some(unavailable_directory.clone());
        browser
            .tab_mut()
            .expanded_directories
            .insert(ancestor_directory.clone(), loading_expanded_directory(1));
        browser
            .tab_mut()
            .expanded_directories
            .insert(unavailable_directory.clone(), loading_expanded_directory(4));
        browser
            .tab_mut()
            .expanded_directories
            .insert(unavailable_child.clone(), loading_expanded_directory(2));
        browser
            .pane_mut()
            .column_viewports
            .insert(ancestor_directory.clone(), ColumnViewport::default());
        browser
            .pane_mut()
            .column_viewports
            .insert(unavailable_directory.clone(), ColumnViewport::default());
        browser
            .pane_mut()
            .column_viewports
            .insert(unavailable_child.clone(), ColumnViewport::default());
        let descendant_cancellation = browser
            .tab()
            .expanded_directories
            .get(&unavailable_child)
            .and_then(|directory| directory.load_cancel.clone())
            .expect("descendant load cancellation");
        reset_recorded_global_errors();

        drop(browser.accept_complete_expanded_directory_fixture(
            crate::model::ExpandedDirectoryLoadRequest {
                pane_id: BrowserPaneId::PRIMARY,
                path: unavailable_directory.clone(),
                generation: 4,
            },
            Err(unavailable_failure(&unavailable_directory)),
        ));

        assert_eq!(
            crate::three_column_view::column_directories(&browser),
            vec![root_directory, ancestor_directory.clone()]
        );
        assert_eq!(
            browser.tab().deepest_open_column_directory,
            Some(ancestor_directory.clone())
        );
        assert_eq!(browser.tab().selected, None);
        assert_eq!(browser.tab().selection_anchor, None);
        assert_eq!(browser.tab().selected_paths.len(), 1);
        assert!(browser.tab().selected_paths.contains(&remaining_selection));
        assert_eq!(browser.tab().expanded_directories.len(), 1);
        assert!(browser
            .tab()
            .expanded_directories
            .contains_key(&ancestor_directory));
        assert_eq!(browser.pane().column_viewports.len(), 1);
        assert!(browser
            .pane()
            .column_viewports
            .contains_key(&ancestor_directory));
        assert!(descendant_cancellation.is_cancelled());
        assert_eq!(browser.current_error(), None);
        assert_eq!(recorded_global_error_count(), 0);
    }

    #[test]
    fn unavailable_deepest_column_preserves_the_preceding_chain() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let root_directory = PathBuf::from("/workspace");
        let first_directory = root_directory.join("A");
        let second_directory = first_directory.join("B");
        let unavailable_directory = second_directory.join("C");
        browser.tab_mut().location = BrowserLocation::Directory(root_directory.clone());
        browser.tab_mut().deepest_open_column_directory = Some(unavailable_directory.clone());
        browser
            .tab_mut()
            .expanded_directories
            .insert(first_directory.clone(), loading_expanded_directory(1));
        browser
            .tab_mut()
            .expanded_directories
            .insert(second_directory.clone(), loading_expanded_directory(2));
        browser
            .tab_mut()
            .expanded_directories
            .insert(unavailable_directory.clone(), loading_expanded_directory(5));

        drop(browser.accept_complete_expanded_directory_fixture(
            crate::model::ExpandedDirectoryLoadRequest {
                pane_id: BrowserPaneId::PRIMARY,
                path: unavailable_directory.clone(),
                generation: 5,
            },
            Err(unavailable_failure(&unavailable_directory)),
        ));

        assert_eq!(
            crate::three_column_view::column_directories(&browser),
            vec![root_directory, first_directory, second_directory.clone()]
        );
        assert_eq!(
            browser.tab().deepest_open_column_directory,
            Some(second_directory)
        );
        assert!(!browser
            .tab()
            .expanded_directories
            .contains_key(&unavailable_directory));
    }

    #[test]
    fn unavailable_middle_column_truncates_an_inactive_pane_chain() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let inactive_pane_id = BrowserPaneId(9);
        let root_directory = PathBuf::from("/workspace");
        let ancestor_directory = root_directory.join("A");
        let unavailable_directory = ancestor_directory.join("B");
        let unavailable_child = unavailable_directory.join("C");
        let mut inactive_tab = BrowserTab::directory(0, root_directory.clone());
        inactive_tab.deepest_open_column_directory = Some(unavailable_child.clone());
        inactive_tab
            .expanded_directories
            .insert(ancestor_directory.clone(), loading_expanded_directory(1));
        inactive_tab
            .expanded_directories
            .insert(unavailable_directory.clone(), loading_expanded_directory(4));
        inactive_tab
            .expanded_directories
            .insert(unavailable_child, loading_expanded_directory(2));
        browser
            .panes
            .push(BrowserPane::new(inactive_pane_id, inactive_tab));
        reset_recorded_global_errors();

        drop(browser.accept_complete_expanded_directory_fixture(
            crate::model::ExpandedDirectoryLoadRequest {
                pane_id: inactive_pane_id,
                path: unavailable_directory.clone(),
                generation: 4,
            },
            Err(unavailable_failure(&unavailable_directory)),
        ));

        let pane = browser.pane_by_id(inactive_pane_id).expect("inactive pane");
        assert_eq!(
            pane.tab().deepest_open_column_directory,
            Some(ancestor_directory.clone())
        );
        assert_eq!(
            pane.tabs[0].deepest_open_column_directory,
            Some(ancestor_directory.clone())
        );
        assert_eq!(
            crate::three_column_view::column_directories_for_pane(
                browser
                    .pane_view(inactive_pane_id)
                    .expect("inactive pane view")
            ),
            vec![root_directory, ancestor_directory]
        );
        assert_eq!(browser.current_error(), None);
        assert_eq!(recorded_global_error_count(), 0);
    }

    #[test]
    fn a_folder_that_cannot_be_read_says_why_where_its_items_would_be() {
        let (mut browser, _) = FileBrowser::new(config::default_user_config());
        let locked_directory = PathBuf::from("/workspace/locked");
        browser.tab_mut().location = BrowserLocation::Directory(locked_directory.clone());
        browser.pane_mut().directory_load_generation = 3;
        browser.tab_mut().directory_collection_phase =
            crate::model::DirectoryCollectionPhase::Discovering;
        reset_recorded_global_errors();

        drop(browser.accept_directory_load_failure(
            DirectoryLoadRequest {
                pane_id: BrowserPaneId::PRIMARY,
                path: locked_directory,
                generation: 3,
            },
            DirectoryLoadFailure::ReadFailed {
                message: "it is damaged".to_owned(),
            },
        ));

        assert!(!browser.tab().directory_collection_phase.is_discovering());
        let failure = browser.tab().read_failure.as_ref();
        assert_eq!(
            failure.map(|failure| &failure.reason),
            Some(&ReadFailureReason::Unreadable("it is damaged".to_owned()))
        );
        assert_eq!(browser.current_error(), None);
    }

    fn unavailable_failure(path: &Path) -> DirectoryLoadFailure {
        DirectoryLoadFailure::DirectoryUnavailable {
            message: format!("directory is unavailable: {path:?}"),
        }
    }

    fn test_entry(path: PathBuf, kind: FileKind) -> DirectoryEntry {
        DirectoryEntry::new(path, kind, EntryMetadata::default(), false)
    }

    fn loading_expanded_directory(generation: u64) -> ExpandedDirectory {
        ExpandedDirectory {
            entries: Default::default(),
            listing_source: None,
            status: ExpandedDirectoryStatus::Loading,
            load_generation: generation,
            load_cancel: Some(tokio_util::sync::CancellationToken::new()),
            directory_order_phase: crate::model::DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        }
    }
}
