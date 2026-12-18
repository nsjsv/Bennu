use std::path::{Path, PathBuf};

use crate::task::Task;

use super::FileBrowser;
use crate::commands::path_suggestions_command;
use crate::model::{
    AddressEditingSession, AddressEditingSessionId, AddressSuggestionRequest, BrowserPaneId,
    BrowserViewMode, Message, NavigationMode, PaneAddressBarTransition, PaneAddressEditingSession,
    PathSuggestionDirection,
};
use crate::view::address_input_id;
use crate::{app::smooth_scroll::smooth_scroll_id, model::ScrollbarRegion};
use bennu_theme::address_bar::{
    completed_path_text, typed_path, PATH_SUGGESTION_INPUT_STABILIZATION_DELAY,
};

impl FileBrowser {
    pub(super) fn begin_address_editing(&mut self, pane_id: BrowserPaneId) -> Task<Message> {
        if self.destructive_action_confirmation.is_some()
            || self.transfer_conflict.is_some()
            || self.archive_creation.is_some()
            || self.archive_extraction.is_some()
            || self.batch_rename.is_some()
            || self.network_connection_editor.is_some()
        {
            return Task::none();
        }

        let Some(address_bar_directory) = self
            .pane_view(pane_id)
            .and_then(|pane| pane.address_bar_directory())
            .map(Path::to_path_buf)
        else {
            return Task::none();
        };

        if self
            .address_editing
            .as_ref()
            .is_some_and(|editing| editing.pane_id == pane_id)
        {
            return focus_address_input(pane_id);
        }

        self.activate_pane(pane_id);

        self.context_menu = None;
        self.open_with = None;
        self.shortcut_capture = None;
        self.operation_queue.close_panel();

        let session_id = AddressEditingSessionId(self.next_address_editing_session_id);
        self.next_address_editing_session_id = self.next_address_editing_session_id.wrapping_add(1);
        self.address_editing = Some(PaneAddressEditingSession {
            pane_id,
            session: AddressEditingSession::new(session_id, &address_bar_directory),
        });
        self.address_bar_transition = Some(PaneAddressBarTransition::retarget(
            self.address_bar_transition.as_ref(),
            pane_id,
            1.0,
            None,
            std::time::Instant::now(),
        ));

        Task::batch([self.commit_rename_if_active(), focus_address_input(pane_id)])
    }

    pub(super) fn update_address_draft(
        &mut self,
        pane_id: BrowserPaneId,
        value: String,
    ) -> Task<Message> {
        if pane_id != self.active_pane_id() {
            return Task::none();
        }
        let Some((address_bar_directory, session)) = self.active_address_editing() else {
            return Task::none();
        };

        let request = session.replace_draft(value, &address_bar_directory);
        if request.draft.trim().is_empty() {
            return Task::none();
        }
        path_suggestion_input_stabilization_command(request)
    }

    pub(super) fn load_stable_address_suggestions(
        &self,
        request: AddressSuggestionRequest,
    ) -> Task<Message> {
        if !self.address_suggestion_request_matches(&request) {
            return Task::none();
        }
        path_suggestions_command(request)
    }

    pub(super) fn accept_address_suggestions(
        &mut self,
        request: AddressSuggestionRequest,
        suggestions: Vec<PathBuf>,
    ) -> Task<Message> {
        if !self.address_suggestion_request_matches(&request) {
            return Task::none();
        }

        let Some(session) = self
            .address_editing
            .as_mut()
            .map(|editing| &mut editing.session)
        else {
            return Task::none();
        };
        session.suggestions = suggestions;
        normalize_address_suggestion_selection(session);
        Task::none()
    }

    pub(super) fn submit_address_editing(&mut self, pane_id: BrowserPaneId) -> Task<Message> {
        if pane_id != self.active_pane_id() {
            return Task::none();
        }
        let Some((address_bar_directory, session)) = self.active_address_editing() else {
            return Task::none();
        };

        if let Some(directory) = desktop_linux::admin_path_from_uri(&session.draft) {
            let Some(editing) = self.take_address_editing_session(pane_id) else {
                return Task::none();
            };
            self.start_address_bar_exit(pane_id, editing.session.draft);
            return self.open_as_administrator(directory, NavigationMode::RecordHistory);
        }
        if let Some(network) = typed_network_address(&session.draft) {
            let Some(editing) = self.take_address_editing_session(pane_id) else {
                return Task::none();
            };
            self.start_address_bar_exit(pane_id, editing.session.draft);
            return match network {
                Ok(target) => self.open_network_address(target),
                Err(error) => {
                    self.show_global_error(tr!("Could not connect network location: %1", error));
                    Task::none()
                }
            };
        }
        let selected_suggestion = session
            .suggestion_selection
            .and_then(|index| session.suggestions.get(index))
            .cloned();
        let parsed_draft = typed_path(
            &session.draft,
            Some(&address_bar_directory),
            &file_core::app_dirs::home_dir(),
        );
        let Some(target) = selected_suggestion.or(parsed_draft) else {
            return self.cancel_address_editing();
        };

        self.finish_address_submission(pane_id, target)
    }

    pub(super) fn submit_address_suggestion(
        &mut self,
        pane_id: BrowserPaneId,
        target: PathBuf,
    ) -> Task<Message> {
        let suggestion_is_current = self.address_editing.as_ref().is_some_and(|editing| {
            editing.pane_id == pane_id
                && pane_id == self.active_pane_id()
                && editing.session.suggestions.contains(&target)
        });
        if !suggestion_is_current {
            return Task::none();
        }

        self.finish_address_submission(pane_id, target)
    }

    fn finish_address_submission(
        &mut self,
        pane_id: BrowserPaneId,
        target: PathBuf,
    ) -> Task<Message> {
        let Some(editing) = self.take_address_editing_session(pane_id) else {
            return Task::none();
        };
        self.start_address_bar_exit(pane_id, editing.session.draft);
        // 多栏里输入的在第一栏下面：第一栏不动，往右一路打开到它，和在栏里一级级点进去一样。
        // 打的字里的 `..` 已经化简掉，这里比的是真正要去的地方。
        let tab = self.tab();
        if tab.view_mode() == BrowserViewMode::Columns
            && tab.current_directory().is_some_and(|first_column| {
                target != first_column && target.starts_with(first_column)
            })
        {
            return self.reveal_in_columns(target.clone(), Some(target));
        }
        self.navigate_to(target, NavigationMode::RecordHistory)
    }

    pub(super) fn cancel_address_editing(&mut self) -> Task<Message> {
        let Some(editing) = self.address_editing.take() else {
            return Task::none();
        };
        self.start_address_bar_exit(editing.pane_id, editing.session.draft);
        Task::none()
    }

    fn take_address_editing_session(
        &mut self,
        pane_id: BrowserPaneId,
    ) -> Option<PaneAddressEditingSession> {
        if self
            .address_editing
            .as_ref()
            .is_some_and(|editing| editing.pane_id == pane_id)
        {
            self.address_editing.take()
        } else {
            None
        }
    }

    fn start_address_bar_exit(&mut self, pane_id: BrowserPaneId, snapshot: String) {
        self.address_bar_transition = Some(PaneAddressBarTransition::retarget(
            self.address_bar_transition.as_ref(),
            pane_id,
            0.0,
            Some(snapshot),
            std::time::Instant::now(),
        ));
    }

    pub(super) fn activate_breadcrumb_target(
        &mut self,
        pane_id: BrowserPaneId,
        target: PathBuf,
    ) -> Task<Message> {
        let Some(pane) = self.pane_view(pane_id) else {
            return Task::none();
        };
        // 点当前文件夹那一段是编辑地址；搜索结果里每一段都是离开搜索去那一层。
        if pane.address_bar_directory() == Some(target.as_path()) {
            return self.begin_address_editing(pane_id);
        }

        let cancel_task = self.cancel_address_editing();
        self.activate_pane(pane_id);
        Task::batch([
            cancel_task,
            self.navigate_to(target, NavigationMode::RecordHistory),
        ])
    }

    pub(super) fn move_path_suggestion_selection_from_keyboard(
        &mut self,
        direction: PathSuggestionDirection,
    ) -> Task<Message> {
        let Some((_, session)) = self.active_address_editing() else {
            return Task::none();
        };
        move_address_suggestion_selection(session, direction);
        Task::none()
    }

    pub(super) fn complete_path_suggestion_from_keyboard(
        &mut self,
        direction: PathSuggestionDirection,
    ) -> Task<Message> {
        let active_pane_id = self.active_pane_id();
        let Some((address_bar_directory, session)) = self.active_address_editing() else {
            return Task::none();
        };
        if session.suggestions.is_empty() {
            return Task::none();
        }

        if session.suggestion_selection.is_none() {
            session.suggestion_selection = Some(0);
        } else if direction == PathSuggestionDirection::Previous {
            move_address_suggestion_selection(session, direction);
        }

        let Some(path) = session
            .suggestion_selection
            .and_then(|index| session.suggestions.get(index))
            .cloned()
        else {
            return Task::none();
        };

        let draft = completed_path_text(&session.draft, &path);
        let request = session.replace_draft(draft, &address_bar_directory);
        Task::batch([
            path_suggestions_command(request),
            crate::task::Task::iced(iced::widget::operation::move_cursor_to_end(
                address_input_id(active_pane_id),
            )),
        ])
    }

    pub(super) fn address_suggestion_keyboard_is_active(&self) -> bool {
        self.address_editing.as_ref().is_some_and(|editing| {
            editing.pane_id == self.active_pane_id() && !editing.session.suggestions.is_empty()
        })
    }

    /// 活动窗格的地址栏编辑会话，连同补全所依据的目录。
    fn active_address_editing(&mut self) -> Option<(PathBuf, &mut AddressEditingSession)> {
        let active_pane_id = self.active_pane_id();
        let address_bar_directory = self
            .pane_view(active_pane_id)?
            .address_bar_directory()?
            .to_path_buf();
        let editing = self
            .address_editing
            .as_mut()
            .filter(|editing| editing.pane_id == active_pane_id)?;
        Some((address_bar_directory, &mut editing.session))
    }

    fn address_suggestion_request_matches(&self, request: &AddressSuggestionRequest) -> bool {
        let active_pane_id = self.active_pane_id();
        let Some(address_bar_directory) = self
            .pane_view(active_pane_id)
            .and_then(|pane| pane.address_bar_directory())
        else {
            return false;
        };
        self.address_editing.as_ref().is_some_and(|editing| {
            editing.pane_id == active_pane_id
                && editing
                    .session
                    .matches_suggestion_request(request, address_bar_directory)
        })
    }

    pub(super) fn address_bar_transition_is_active(&self) -> bool {
        self.address_bar_transition
            .as_ref()
            .is_some_and(|owned| !owned.transition.is_complete())
    }

    pub(super) fn advance_address_bar_transition(&mut self) -> Task<Message> {
        let should_remove = self.address_bar_transition.as_ref().is_some_and(|owned| {
            owned.transition.is_complete() && owned.transition.target_fraction() <= f32::EPSILON
        });
        if should_remove {
            self.address_bar_transition = None;
        }
        Task::none()
    }

    pub(super) fn reveal_address_bar_current_segment(
        &mut self,
        pane_id: BrowserPaneId,
    ) -> Task<Message> {
        crate::task::Task::iced(iced::widget::operation::scroll_to(
            smooth_scroll_id(&ScrollbarRegion::AddressBar(pane_id)),
            iced::widget::scrollable::AbsoluteOffset {
                x: f32::MAX,
                y: 0.0,
            },
        ))
        .chain(self.request_breadcrumb_drop_target_bounds_measurement())
    }
}

fn focus_address_input(pane_id: BrowserPaneId) -> Task<Message> {
    let input_id = address_input_id(pane_id);
    Task::batch([
        crate::task::Task::iced(iced::widget::operation::focus(input_id.clone())),
        crate::task::Task::iced(iced::widget::operation::select_all(input_id)),
    ])
}

fn normalize_address_suggestion_selection(session: &mut AddressEditingSession) {
    if session.suggestions.is_empty() {
        session.suggestion_selection = None;
        return;
    }

    session.suggestion_selection = session
        .suggestion_selection
        .filter(|index| *index < session.suggestions.len());
}

fn move_address_suggestion_selection(
    session: &mut AddressEditingSession,
    direction: PathSuggestionDirection,
) {
    if session.suggestions.is_empty() {
        session.suggestion_selection = None;
        return;
    }

    let last_index = session.suggestions.len() - 1;
    let Some(current_index) = session.suggestion_selection else {
        session.suggestion_selection = Some(match direction {
            PathSuggestionDirection::Next => 0,
            PathSuggestionDirection::Previous => last_index,
        });
        return;
    };

    session.suggestion_selection = Some(match direction {
        PathSuggestionDirection::Next if current_index >= last_index => 0,
        PathSuggestionDirection::Next => current_index + 1,
        PathSuggestionDirection::Previous if current_index == 0 => last_index,
        PathSuggestionDirection::Previous => current_index - 1,
    });
}

fn path_suggestion_input_stabilization_command(request: AddressSuggestionRequest) -> Task<Message> {
    Task::perform(
        async move {
            tokio::time::sleep(PATH_SUGGESTION_INPUT_STABILIZATION_DELAY).await;
            request
        },
        Message::AddressSuggestionInputStabilized,
    )
}

/// 打的是网络地址（`smb://`、`sftp://`……，不是 `file://`）时认出来：共享、服务器挂载打开，
/// 没写共享的 `smb://电脑` 进去看它的共享；认不出的协议、带密码的地址给出原因。
pub(super) fn typed_network_address(
    draft: &str,
) -> Option<Result<desktop_linux::NetworkTarget, String>> {
    let draft = draft.trim();
    let (scheme, _) = draft.split_once("://")?;
    if scheme.is_empty() || scheme.eq_ignore_ascii_case("file") || scheme.contains('/') {
        return None;
    }
    Some(desktop_linux::NetworkTarget::parse(draft).map_err(|error| error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BrowserLocation;

    #[test]
    fn cancellation_rejects_debounce_and_loaded_results() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/tmp"));
        let _ = browser.begin_address_editing(BrowserPaneId::PRIMARY);
        let session = &mut browser
            .address_editing
            .as_mut()
            .expect("editing session")
            .session;
        session.draft = "docs".to_owned();
        let request = session.next_suggestion_request(Path::new("/tmp"));

        let _ = browser.cancel_address_editing();
        assert!(!browser.address_suggestion_request_matches(&request));
        let _ = browser.accept_address_suggestions(request, vec![PathBuf::from("/tmp/stale")]);
        assert!(browser.address_editing.is_none());
    }

    #[test]
    fn suggestion_keyboard_requires_active_editing_session() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());

        assert!(!browser.address_suggestion_keyboard_is_active());
        let _ = browser.move_path_suggestion_selection_from_keyboard(PathSuggestionDirection::Next);
        assert!(browser.address_editing.is_none());
    }

    #[test]
    fn losing_address_input_focus_cancels_current_editing_session() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let pane_id = BrowserPaneId::PRIMARY;
        let _ = browser.begin_address_editing(pane_id);

        let _ = browser.update(Message::AddressInputFocusChecked(pane_id, false));

        assert!(browser.address_editing.is_none());
    }

    #[test]
    fn column_address_editing_uses_deepest_open_directory_as_base() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let current_dir = PathBuf::from("/workspace");
        let deepest_open_directory = current_dir.join("project/src");
        browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
        browser
            .tab_mut()
            .choose_view_mode(crate::model::BrowserViewMode::Columns);
        browser.tab_mut().deepest_open_column_directory = Some(deepest_open_directory.clone());

        let _ = browser.begin_address_editing(BrowserPaneId::PRIMARY);

        assert_eq!(
            browser
                .address_editing
                .as_ref()
                .map(|editing| editing.session.draft.clone()),
            Some(deepest_open_directory.to_string_lossy().into_owned())
        );

        let _ = browser.update_address_draft(BrowserPaneId::PRIMARY, "child".to_owned());
        let _ = browser.submit_address_editing(BrowserPaneId::PRIMARY);

        // 输入的在第一栏下面：第一栏不动，往右开到它。
        assert_eq!(browser.tab().current_directory().unwrap(), current_dir);
        assert_eq!(
            browser.tab().deepest_open_column_directory,
            Some(deepest_open_directory.join("child"))
        );
    }

    #[test]
    fn typed_home_and_parent_folders_are_resolved_before_navigating() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        let first_column = PathBuf::from("/workspace");
        browser.tab_mut().location = BrowserLocation::Directory(first_column.clone());
        browser
            .tab_mut()
            .choose_view_mode(crate::model::BrowserViewMode::Columns);
        browser.tab_mut().deepest_open_column_directory = Some(first_column.join("project/src"));
        let type_address = |browser: &mut FileBrowser, text: &str| {
            let _ = browser.begin_address_editing(BrowserPaneId::PRIMARY);
            let _ = browser.update_address_draft(BrowserPaneId::PRIMARY, text.to_owned());
            let _ = browser.submit_address_editing(BrowserPaneId::PRIMARY);
        };

        // `..` 从最深那栏退一级，还在第一栏下面：第一栏不动，最深一栏换成上一级。
        type_address(&mut browser, "..");
        assert_eq!(
            browser.tab().current_directory(),
            Some(first_column.as_path())
        );
        assert_eq!(
            browser.tab().deepest_open_column_directory,
            Some(first_column.join("project"))
        );

        type_address(&mut browser, "~/");
        assert_eq!(
            browser.tab().current_directory(),
            Some(file_core::app_dirs::home_dir().as_path())
        );
    }

    /// 在文件里一上来打 `/` 或 `~` 是要输入路径：地址栏接过去，字已经在里面。打名字打到一半的
    /// `~` 还算名字的一部分。
    #[test]
    fn typing_a_slash_or_tilde_in_the_files_starts_typing_a_path() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/tmp"));
        let draft = |browser: &FileBrowser| {
            browser
                .address_editing
                .as_ref()
                .map(|editing| editing.session.draft.clone())
        };

        let _ = browser.jump_to_typed_name('~');
        assert_eq!(draft(&browser).as_deref(), Some("~"));
        let _ = browser.cancel_address_editing();

        let _ = browser.jump_to_typed_name('/');
        assert_eq!(draft(&browser).as_deref(), Some("/"));
        let _ = browser.cancel_address_editing();

        let _ = browser.jump_to_typed_name('a');
        let _ = browser.jump_to_typed_name('~');
        assert_eq!(draft(&browser), None);
    }

    /// Tab 补全只补最后一段，打的 `..` 原样留着；新建议回来之前再按 Tab 不会补成
    /// `Documents/Documents/`（旧建议是按旧草稿读的，补全时已作废）。
    #[test]
    fn tab_completion_keeps_the_typed_dots() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/w/here"));
        let pane_id = BrowserPaneId::PRIMARY;
        let _ = browser.begin_address_editing(pane_id);
        let _ = browser.update_address_draft(pane_id, "../Do".to_owned());
        browser
            .address_editing
            .as_mut()
            .unwrap()
            .session
            .suggestions = vec![PathBuf::from("/w/Documents")];
        let draft = |browser: &FileBrowser| {
            browser
                .address_editing
                .as_ref()
                .map(|editing| editing.session.draft.clone())
        };

        let _ = browser.complete_path_suggestion_from_keyboard(PathSuggestionDirection::Next);
        assert_eq!(draft(&browser).as_deref(), Some("../Documents/"));

        let _ = browser.complete_path_suggestion_from_keyboard(PathSuggestionDirection::Next);
        assert_eq!(draft(&browser).as_deref(), Some("../Documents/"));
    }

    #[test]
    fn trash_view_never_begins_address_editing() {
        let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
        browser.tab_mut().location = BrowserLocation::Trash;

        let _ = browser.begin_address_editing(BrowserPaneId::PRIMARY);

        assert!(browser.address_editing.is_none());
    }
}
