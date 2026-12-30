use std::collections::HashSet;
use std::path::PathBuf;

use crate::task::{Task, UiTask};
use desktop_linux::{DesktopActivationEvent, DesktopStartupId, LocalWorkspaceRequest};

use super::startup::StartupLocation;
use super::FileBrowser;
use crate::model::{
    BrowserLocation, BrowserTab, FilePropertiesTargetSet, Message, SearchFilterPresetState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct DesktopWorkspaceMergePlan {
    tabs: Vec<DesktopTabMerge>,
    next_tab_id: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DesktopTabMerge {
    pane_id: crate::model::BrowserPaneId,
    tab_id: usize,
    directory: PathBuf,
    selected_paths: Vec<PathBuf>,
    placement: DesktopTabPlacement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DesktopTabPlacement {
    Reuse,
    Append,
}

impl FileBrowser {
    pub(super) fn accepts_desktop_requests(&self) -> bool {
        self.startup_location == StartupLocation::Shown
    }

    /// 启动位置摆上之前，请求先排着：先合并进窗口的标签会被随后摆上的启动位置整个换掉（没带路径启动、路径随后
    /// 经总线送到时就是这样）。
    pub(super) fn receive_desktop_activation(
        &mut self,
        event: DesktopActivationEvent,
    ) -> Task<Message> {
        if self.accepts_desktop_requests() {
            return self.accept_desktop_activation(event);
        }
        self.waiting_activations.push(event);
        Task::none()
    }

    #[cfg(test)]
    pub(crate) fn waiting_activations(&self) -> &[DesktopActivationEvent] {
        &self.waiting_activations
    }

    pub(super) fn accept_desktop_activation(
        &mut self,
        event: DesktopActivationEvent,
    ) -> Task<Message> {
        match event {
            DesktopActivationEvent::EditFiles(paths, startup_id) => {
                tracing::debug!(
                    target: "app_ui::desktop_activation",
                    startup_id = startup_id.as_str(),
                    file_count = paths.len(),
                    "desktop activation requested editing files"
                );
                self.edit_articles(paths, startup_id.activation_token().map(str::to_owned))
            }
            DesktopActivationEvent::FocusMainWindow(startup_id) => {
                tracing::debug!(
                    target: "app_ui::desktop_activation",
                    startup_id = startup_id.as_str(),
                    "desktop activation requested main window focus"
                );
                self.focus_main_window(&startup_id)
            }
            DesktopActivationEvent::MergeWorkspace(workspace, startup_id) => {
                tracing::debug!(
                    target: "app_ui::desktop_activation",
                    startup_id = startup_id.as_str(),
                    tab_count = workspace.tabs().len(),
                    "desktop activation requested workspace merge"
                );
                self.merge_desktop_workspace(workspace, &startup_id)
            }
            DesktopActivationEvent::OpenSuperBox(startup_id) => {
                tracing::debug!(
                    target: "app_ui::desktop_activation",
                    startup_id = startup_id.as_str(),
                    "desktop activation requested the super box"
                );
                Task::batch([self.focus_main_window(&startup_id), self.open_super_box()])
            }
            DesktopActivationEvent::Search(text, startup_id) => {
                tracing::debug!(
                    target: "app_ui::desktop_activation",
                    startup_id = startup_id.as_str(),
                    "desktop activation requested a search"
                );
                Task::batch([
                    self.focus_main_window(&startup_id),
                    self.open_search_with(text, SearchFilterPresetState::default()),
                ])
            }
            DesktopActivationEvent::HideMainWindow => {
                tracing::debug!(
                    target: "app_ui::desktop_activation",
                    "desktop activation requested closing the main window"
                );
                self.begin_application_shutdown()
            }
            DesktopActivationEvent::ToggleMainWindow(startup_id) => {
                tracing::debug!(
                    target: "app_ui::desktop_activation",
                    startup_id = startup_id.as_str(),
                    "desktop activation requested toggling the main window"
                );
                if self.system_focused_window.is_some() {
                    self.begin_application_shutdown()
                } else {
                    self.focus_main_window(&startup_id)
                }
            }
            DesktopActivationEvent::OpenProperties(targets, startup_id) => {
                tracing::debug!(
                    target: "app_ui::desktop_activation",
                    startup_id = startup_id.as_str(),
                    target_count = targets.paths().len(),
                    "desktop activation requested properties"
                );
                let targets = FilePropertiesTargetSet::new(targets.paths().to_vec())
                    .expect("desktop property targets are non-empty");
                self.open_file_properties_targets(targets)
            }
            DesktopActivationEvent::ShownFoldersRequested(reply) => {
                reply.send(self.shown_folders());
                Task::none()
            }
        }
    }

    /// 主窗口里看得见的文件夹：每个窗格地址栏上的那个，正在用的窗格在前；回收站、搜索不算。
    fn shown_folders(&self) -> Vec<PathBuf> {
        let active = self.active_pane_id();
        let panes = std::iter::once(active).chain(
            self.panes
                .iter()
                .map(|pane| pane.id)
                .filter(|pane| *pane != active),
        );
        let mut folders = Vec::new();
        for pane in panes {
            let Some(folder) = self
                .pane_view(pane)
                .and_then(|view| view.address_bar_directory())
            else {
                continue;
            };
            if !folders.iter().any(|shown: &PathBuf| shown == folder) {
                folders.push(folder.to_path_buf());
            }
        }
        folders
    }

    pub(super) fn accept_desktop_activation_runtime_failure(
        &mut self,
        error: String,
    ) -> Task<Message> {
        self.file_manager_activation = None;
        self.show_global_error(tr!(
            "Other programs can no longer reach this window: %1",
            error
        ));
        Task::none()
    }

    fn focus_main_window(&mut self, startup_id: &DesktopStartupId) -> Task<Message> {
        self.raise_main_window(startup_id.activation_token().map(str::to_owned))
    }

    /// `token` 是叫它的那一边给的激活令牌。
    pub(super) fn raise_main_window(&mut self, token: Option<String>) -> Task<Message> {
        self.focused_window = self.main_window;
        Task::ui(crate::ui_request::UiRequest::FocusMainWindow { token })
    }

    fn prepare_desktop_workspace_merge(&mut self) -> Task<Message> {
        let commit_rename = self.commit_rename_if_active();
        self.cancel_address_editing();
        let leave_search = self.leave_search();

        self.destructive_action_confirmation = None;
        self.file_drop_prompt = None;
        self.offered_program = None;
        self.admin_open_prompt = None;
        self.many_openings = None;
        self.transfer_conflict = None;
        self.archive_creation = None;
        self.archive_extraction = None;
        self.batch_rename = None;
        self.network_connection_editor = None;
        self.open_with = None;
        self.shortcut_capture = None;
        self.operation_queue.close_panel();
        self.clear_transient_interaction_state();

        Task::batch([commit_rename, leave_search])
    }

    fn merge_desktop_workspace(
        &mut self,
        workspace: LocalWorkspaceRequest,
        startup_id: &DesktopStartupId,
    ) -> Task<Message> {
        let prepare_workspace_merge = self.prepare_desktop_workspace_merge();
        let original_active_pane_id = self.active_pane_id();
        let occupied_tab_ids = self
            .panes
            .iter()
            .flat_map(|pane| pane.tabs.iter().map(|tab| tab.id))
            .collect::<HashSet<_>>();
        let plan = desktop_workspace_merge_plan(
            &workspace,
            &self.panes,
            original_active_pane_id,
            self.active_tab_id(),
            &occupied_tab_ids,
            self.next_tab_id,
        );
        let first_target = plan
            .tabs
            .first()
            .expect("validated desktop workspace has a tab");
        let first_target_pane_id = first_target.pane_id;
        let first_target_tab_id = first_target.tab_id;

        for tab_merge in &plan.tabs {
            let folder = BrowserLocation::Directory(tab_merge.directory.clone());
            let new_tab = self.new_tab_at(tab_merge.tab_id, folder);
            let pane = self
                .pane_by_id_mut(tab_merge.pane_id)
                .expect("merge plan references existing pane");
            match tab_merge.placement {
                DesktopTabPlacement::Reuse => {
                    let tab = pane
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.id == tab_merge.tab_id)
                        .expect("merge plan references existing tab");
                    replace_tab_selection(tab, &tab_merge.selected_paths);
                }
                DesktopTabPlacement::Append => {
                    let mut tab = new_tab;
                    replace_tab_selection(&mut tab, &tab_merge.selected_paths);
                    pane.tabs.push(tab);
                }
            }
        }
        self.next_tab_id = plan.next_tab_id;

        self.reset_active_pane_context();
        if first_target_pane_id != original_active_pane_id {
            self.activate_pane(first_target_pane_id);
        }

        let activate_first_target = if first_target_tab_id == self.active_tab_id() {
            self.reload_current()
        } else {
            self.select_tab(first_target_tab_id)
        };

        Task::batch([
            prepare_workspace_merge,
            activate_first_target,
            self.request_browser_session_save(),
            self.focus_main_window(startup_id),
        ])
    }
}

fn desktop_workspace_merge_plan(
    workspace: &LocalWorkspaceRequest,
    panes: &[crate::model::BrowserPane],
    active_pane_id: crate::model::BrowserPaneId,
    active_tab_id: usize,
    occupied_tab_ids: &HashSet<usize>,
    next_tab_id: usize,
) -> DesktopWorkspaceMergePlan {
    let mut allocated_ids = occupied_tab_ids.clone();
    let mut next_tab_id = next_tab_id;
    let mut planned_tabs = Vec::with_capacity(workspace.tabs().len());

    for requested_tab in workspace.tabs() {
        let reusable_tab = panes
            .iter()
            .find(|pane| pane.id == active_pane_id)
            .and_then(|pane| {
                pane.tabs
                    .iter()
                    .find(|tab| {
                        tab.id == active_tab_id
                            && tab.current_directory() == Some(requested_tab.directory())
                    })
                    .map(|tab| (pane.id, tab))
            })
            .or_else(|| {
                panes.iter().find_map(|pane| {
                    pane.tabs
                        .iter()
                        .find(|tab| tab.current_directory() == Some(requested_tab.directory()))
                        .map(|tab| (pane.id, tab))
                })
            });
        let (pane_id, tab_id, placement) = if let Some((pane_id, tab)) = reusable_tab {
            (pane_id, tab.id, DesktopTabPlacement::Reuse)
        } else {
            while allocated_ids.contains(&next_tab_id) {
                next_tab_id = next_tab_id.wrapping_add(1);
            }
            let allocated = next_tab_id;
            allocated_ids.insert(allocated);
            next_tab_id = next_tab_id.wrapping_add(1);
            (active_pane_id, allocated, DesktopTabPlacement::Append)
        };
        planned_tabs.push(DesktopTabMerge {
            pane_id,
            tab_id,
            directory: requested_tab.directory().to_path_buf(),
            selected_paths: requested_tab.selected_paths().to_vec(),
            placement,
        });
    }

    DesktopWorkspaceMergePlan {
        tabs: planned_tabs,
        next_tab_id,
    }
}

fn replace_tab_selection(tab: &mut BrowserTab, selected_paths: &[PathBuf]) {
    tab.selected = selected_paths.first().cloned();
    tab.selected_paths = selected_paths.iter().cloned().collect();
    tab.selection_anchor = selected_paths.first().cloned();
    // 点名的是隐藏文件时也要列出来。只是打开文件夹的，不动已经开着的栏。
    if let Some(named) = selected_paths.first() {
        tab.revealed_path = Some(named.clone());
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::model::{AddressEditingSession, AddressEditingSessionId, PaneAddressEditingSession};
    use desktop_linux::DesktopStartupId;
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn merge_plan_reuses_active_then_stable_tabs_and_allocates_unoccupied_ids() {
        let root = TempDir::new().expect("create root");
        let first = root.path().join("first");
        let second = root.path().join("second");
        let third = root.path().join("third");
        fs::create_dir_all(&first).expect("create first");
        fs::create_dir_all(&second).expect("create second");
        fs::create_dir_all(&third).expect("create third");
        let workspace = LocalWorkspaceRequest::from_cli_paths(vec![
            second.clone(),
            first.clone(),
            third.clone(),
        ])
        .expect("classify workspace");
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.pane_mut().tabs = vec![
            BrowserTab::directory(5, first.clone()),
            BrowserTab::directory(7, second.clone()),
        ];
        browser.pane_mut().active_tab_id = 7;
        let active_pane_id = browser.active_pane_id();

        let plan = desktop_workspace_merge_plan(
            &workspace,
            &browser.panes,
            active_pane_id,
            7,
            &HashSet::from([5, 7, 8]),
            7,
        );

        assert_eq!(
            plan.tabs
                .iter()
                .map(|tab| (tab.pane_id, tab.tab_id, tab.placement))
                .collect::<Vec<_>>(),
            vec![
                (active_pane_id, 7, DesktopTabPlacement::Reuse),
                (active_pane_id, 5, DesktopTabPlacement::Reuse),
                (active_pane_id, 9, DesktopTabPlacement::Append),
            ]
        );
        assert_eq!(plan.next_tab_id, 10);
    }

    #[test]
    fn merge_reuses_inactive_pane_and_appends_missing_tabs_to_original_active_pane() {
        let root = TempDir::new().expect("create root");
        let active_directory = root.path().join("active");
        let inactive_directory = root.path().join("inactive");
        let missing_directory = root.path().join("missing");
        fs::create_dir_all(&active_directory).expect("create active");
        fs::create_dir_all(&inactive_directory).expect("create inactive");
        fs::create_dir_all(&missing_directory).expect("create missing");
        let selected = inactive_directory.join("selected.txt");
        fs::write(&selected, b"selected").expect("write selected");
        let workspace = LocalWorkspaceRequest::from_cli_paths(vec![
            selected.clone(),
            missing_directory.clone(),
        ])
        .expect("classify workspace");

        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let primary = crate::model::BrowserPaneId::PRIMARY;
        let secondary = crate::model::BrowserPaneId(1);
        browser.pane_mut().tabs = vec![BrowserTab::directory(0, active_directory.clone())];
        browser.pane_mut().active_tab_id = 0;
        browser.panes.push(crate::model::BrowserPane::new(
            secondary,
            BrowserTab::directory(5, inactive_directory.clone()),
        ));
        browser.pane_layout = crate::model::BrowserPaneLayout::Split {
            axis: crate::model::SplitAxis::Horizontal,
            first: primary,
            second: secondary,
            active: primary,
            first_portion: 500,
        };
        browser.next_tab_id = 5;

        let _task = browser.merge_desktop_workspace(workspace, &DesktopStartupId::none());

        assert_eq!(browser.active_pane_id(), secondary);
        assert_eq!(browser.active_tab_id(), 5);
        assert_eq!(browser.tab().selected_paths, HashSet::from([selected]));
        let primary_pane = browser.pane_by_id(primary).expect("primary pane");
        assert_eq!(primary_pane.tabs.len(), 2);
        assert_eq!(
            primary_pane.tabs[0].current_directory().unwrap(),
            active_directory
        );
        assert_eq!(
            primary_pane.tabs[1].current_directory().unwrap(),
            missing_directory
        );
        assert_eq!(primary_pane.tabs[1].id, 6);
        assert_eq!(browser.next_tab_id, 7);
    }

    #[test]
    fn merge_reusing_current_tab_clears_the_previous_address_session() {
        let root = TempDir::new().expect("create root");
        let requested = root.path().join("requested");
        fs::create_dir_all(&requested).expect("create requested");
        let workspace = LocalWorkspaceRequest::from_cli_paths(vec![requested.clone()])
            .expect("classify workspace");
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.pane_mut().tabs = vec![BrowserTab::directory(0, requested.clone())];
        browser.pane_mut().active_tab_id = 0;
        browser.address_editing = Some(PaneAddressEditingSession {
            pane_id: browser.active_pane_id(),
            session: AddressEditingSession::new(AddressEditingSessionId(1), &requested),
            select_all_requests: 1,
        });

        let _task = browser.merge_desktop_workspace(workspace, &DesktopStartupId::none());

        assert!(browser.address_editing.is_none());
    }

    #[test]
    fn merge_replaces_only_requested_tab_selection_and_preserves_other_tabs() {
        let root = TempDir::new().expect("create root");
        let requested = root.path().join("requested");
        let untouched = root.path().join("untouched");
        fs::create_dir_all(&requested).expect("create requested");
        fs::create_dir_all(&untouched).expect("create untouched");
        let selected = requested.join("selected.txt");
        fs::write(&selected, b"selected").expect("write selected");
        let workspace = LocalWorkspaceRequest::from_cli_paths(vec![selected.clone()])
            .expect("classify workspace");
        let (mut browser, _task) = FileBrowser::new(crate::config::ui_thread_startup_config());
        browser.pane_mut().tabs = vec![
            BrowserTab::directory(0, requested.clone()),
            BrowserTab::directory(1, untouched.clone()),
        ];
        browser.pane_mut().active_tab_id = 0;
        browser.next_tab_id = 2;
        let untouched_before = browser.pane().tabs[1].clone();

        let _task = browser.merge_desktop_workspace(workspace, &DesktopStartupId::none());

        let tabs = &browser.pane().tabs;
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0].selected, Some(selected.clone()));
        assert_eq!(tabs[0].selected_paths, HashSet::from([selected]));
        assert_eq!(
            tabs[1].current_directory().unwrap(),
            untouched_before.current_directory().unwrap()
        );
        assert_eq!(tabs[1].back_stack, untouched_before.back_stack);
    }

    #[test]
    fn hide_closes_the_main_window_like_the_close_button() {
        let (mut browser, _task) = FileBrowser::new(crate::config::ui_thread_startup_config());

        let _task = browser.accept_desktop_activation(DesktopActivationEvent::HideMainWindow);

        assert!(browser.application_shutdown_phase.is_draining());
    }

    #[test]
    fn toggle_closes_a_window_that_is_in_front_and_raises_one_that_is_not() {
        let toggle = || DesktopActivationEvent::ToggleMainWindow(DesktopStartupId::none());
        let (mut browser, _task) = FileBrowser::new(crate::config::ui_thread_startup_config());

        let _task = browser.accept_desktop_activation(toggle());
        assert!(browser.application_shutdown_phase.is_running());

        browser.system_focused_window = Some(browser.main_window);
        let _task = browser.accept_desktop_activation(toggle());
        assert!(browser.application_shutdown_phase.is_draining());
    }

    #[test]
    fn a_picker_asking_gets_the_folder_in_view_but_not_the_trash() {
        let (mut browser, _task) = FileBrowser::new(crate::config::ui_thread_startup_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
        let (reply, mut receiver) = desktop_linux::ShownFoldersReply::channel();
        let _task =
            browser.accept_desktop_activation(DesktopActivationEvent::ShownFoldersRequested(reply));
        assert_eq!(receiver.try_recv().unwrap(), [PathBuf::from("/workspace")]);

        browser.tab_mut().location = BrowserLocation::Trash;
        let (reply, mut receiver) = desktop_linux::ShownFoldersReply::channel();
        let _task =
            browser.accept_desktop_activation(DesktopActivationEvent::ShownFoldersRequested(reply));
        assert_eq!(receiver.try_recv().unwrap(), Vec::<PathBuf>::new());
    }

    /// 命令行转发过来的没有令牌：交空的令牌合成器不认，窗口提不到前面。
    #[tokio::test]
    async fn focusing_without_a_startup_id_asks_for_a_token_of_our_own() {
        use crate::task::Action;
        use crate::ui_request::UiRequest;
        use futures::StreamExt;

        let mut browser = FileBrowser::new(crate::config::default_user_config()).0;
        let actions: Vec<_> = browser
            .focus_main_window(&DesktopStartupId::none())
            .into_stream()
            .expect("有活")
            .collect()
            .await;

        assert!(matches!(
            actions[..],
            [Action::Request(UiRequest::FocusMainWindow { token: None })]
        ));
    }

    /// 交进来的选中（ShowItems、命令行）列表到了还选着它（视图照选中项滚）：标签本来就开着这个文件夹、新开标签都一样。
    #[tokio::test]
    async fn a_shown_item_stays_selected_once_its_folder_is_listed() {
        let root = TempDir::new().expect("create root");
        for index in 0..100 {
            fs::write(root.path().join(format!("{index:03}.txt")), b"").expect("write file");
        }
        let last = root.path().join("099.txt");
        for current in [root.path().to_path_buf(), root.path().join("elsewhere")] {
            let workspace = LocalWorkspaceRequest::from_cli_paths(vec![last.clone()])
                .expect("classify workspace");
            let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
            browser.pane_mut().tabs = vec![BrowserTab::directory(0, current.clone())];
            browser.pane_mut().active_tab_id = 0;
            browser.next_tab_id = 1;

            drop(browser.merge_desktop_workspace(workspace, &DesktopStartupId::none()));

            let request = browser.next_directory_load_request(root.path().to_path_buf());
            let scan = file_core::scan_directory(
                root.path(),
                browser.listing_options(browser.active_pane_id(), root.path()),
            )
            .await
            .expect("scan folder");
            drop(browser.accept_complete_directory_fixture(request, scan));

            assert_eq!(browser.tab().selected.as_deref(), Some(last.as_path()));
        }
    }
}
