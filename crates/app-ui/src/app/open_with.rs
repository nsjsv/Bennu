use std::path::PathBuf;

use crate::task::{Task, UiTask};
use desktop_linux::{Application, ApplicationLaunch, CommandHost, TypeApplications};

use super::global_error::GlobalErrorSource;
use super::FileBrowser;
use crate::commands::{
    application_icons_command, choose_program_command, open_with_launch_command,
    open_with_listing_command, other_applications_command,
};
use crate::model::Message;
use crate::open_with::{OpenWithRequestId, OpenWithState, OpenWithTypes};
use crate::ui_request::{TextField, TextSelection, UiRequest};

#[derive(Debug, Clone)]
pub(crate) enum OpenWithMessage {
    /// 右键「打开方式」：点的那一项在选中里就是全部选中的，否则只有它。
    Requested(PathBuf),
    Listed(
        OpenWithRequestId,
        Result<(OpenWithTypes, TypeApplications), String>,
    ),
    ShowAllRequested,
    OthersLoaded(OpenWithRequestId, Result<Vec<Application>, String>),
    IconsLoaded(
        OpenWithRequestId,
        Vec<(String, iced::widget::image::Handle)>,
    ),
    QueryChanged(String),
    /// 输入框里按回车。
    QuerySubmitted,
    BrowseRequested,
    ProgramChosen(OpenWithRequestId, Result<Option<PathBuf>, String>),
    SetAsDefaultToggled(bool),
    RunInTerminalToggled(bool),
    ApplicationChosen(String),
    CommandChosen,
    Finished(Result<(), String>),
}

impl FileBrowser {
    pub(super) fn update_open_with(&mut self, message: OpenWithMessage) -> Task<Message> {
        match message {
            OpenWithMessage::Requested(path) => {
                let selection = self.selected_paths_for_operation();
                let paths = if selection.contains(&path) {
                    selection
                } else {
                    vec![path]
                };
                let rename_command = self.commit_rename_if_active();
                Task::batch([rename_command, self.show_open_with(paths, None)])
            }
            OpenWithMessage::Listed(request, listing) => {
                self.accept_open_with_listing(request, listing)
            }
            OpenWithMessage::ShowAllRequested => {
                let Some(open_with) = &mut self.open_with else {
                    return Task::none();
                };
                if open_with.begin_loading_others() {
                    other_applications_command(open_with.request())
                } else {
                    Task::none()
                }
            }
            OpenWithMessage::OthersLoaded(request, others) => {
                let Some(open_with) = self.open_with_of(request) else {
                    return Task::none();
                };
                match others {
                    Ok(others) => {
                        open_with.accept_others(others);
                        application_icons_command(request, open_with.other_icons())
                    }
                    Err(error) => {
                        open_with.accept_others(Vec::new());
                        self.show_global_error_from(GlobalErrorSource::Launch, error);
                        Task::none()
                    }
                }
            }
            OpenWithMessage::IconsLoaded(request, icons) => {
                if let Some(open_with) = self.open_with_of(request) {
                    open_with.accept_icons(icons);
                }
                Task::none()
            }
            OpenWithMessage::QueryChanged(query) => self.change_open_with_query(query),
            OpenWithMessage::QuerySubmitted => {
                let launch = self
                    .open_with
                    .as_ref()
                    .and_then(OpenWithState::first_launch);
                launch.map_or_else(Task::none, |launch| self.launch_open_with(launch))
            }
            OpenWithMessage::BrowseRequested => self
                .open_with
                .as_ref()
                .map_or_else(Task::none, |open_with| {
                    choose_program_command(open_with.request())
                }),
            OpenWithMessage::ProgramChosen(request, chosen) => {
                if self.open_with_of(request).is_none() {
                    return Task::none();
                }
                match chosen {
                    Ok(Some(program)) => self.change_open_with_query(
                        desktop_linux::command_argument(&program.to_string_lossy()),
                    ),
                    Ok(None) => Task::none(),
                    Err(error) => {
                        self.show_global_error_from(GlobalErrorSource::Launch, error);
                        Task::none()
                    }
                }
            }
            OpenWithMessage::SetAsDefaultToggled(selected) => {
                if let Some(open_with) = &mut self.open_with {
                    open_with.select_set_as_default(selected);
                }
                Task::none()
            }
            OpenWithMessage::RunInTerminalToggled(selected) => {
                if let Some(open_with) = &mut self.open_with {
                    open_with.select_command_host(if selected {
                        CommandHost::Terminal
                    } else {
                        CommandHost::Direct
                    });
                }
                Task::none()
            }
            OpenWithMessage::ApplicationChosen(desktop_id) => {
                let launch = self
                    .open_with
                    .as_ref()
                    .map(|open_with| open_with.application_launch(&desktop_id));
                launch.map_or_else(Task::none, |launch| self.launch_open_with(launch))
            }
            OpenWithMessage::CommandChosen => {
                let launch = self.open_with.as_ref().map(OpenWithState::command_launch);
                launch.map_or_else(Task::none, |launch| self.launch_open_with(launch))
            }
            OpenWithMessage::Finished(result) => {
                match result {
                    Ok(()) => self.retract_global_error(GlobalErrorSource::Launch),
                    Err(error) => self.show_global_error_from(GlobalErrorSource::Launch, error),
                }
                Task::none()
            }
        }
    }

    pub(super) fn request_open_with_after_default_open_failed(
        &mut self,
        path: PathBuf,
        fallback_error: String,
    ) -> Task<Message> {
        self.show_open_with(vec![path], Some(fallback_error))
    }

    pub(super) fn show_open_with(
        &mut self,
        paths: Vec<PathBuf>,
        fallback_error: Option<String>,
    ) -> Task<Message> {
        let open_with = OpenWithState::new(paths.clone(), fallback_error);
        let request = open_with.request();
        self.open_with = Some(open_with);
        self.prepare_open_with_floating_state();
        Task::batch([
            open_with_listing_command(request, paths),
            Task::ui(UiRequest::Focus {
                field: TextField::OpenWithQuery,
                selection: TextSelection::Keep,
            }),
        ])
    }

    fn open_with_of(&mut self, request: OpenWithRequestId) -> Option<&mut OpenWithState> {
        self.open_with
            .as_mut()
            .filter(|open_with| open_with.request() == request)
    }

    fn accept_open_with_listing(
        &mut self,
        request: OpenWithRequestId,
        listing: Result<(OpenWithTypes, TypeApplications), String>,
    ) -> Task<Message> {
        let Some(open_with) = self.open_with_of(request) else {
            return Task::none();
        };
        match listing {
            Ok((types, applications)) => {
                open_with.accept_listing(types, applications);
                let icons = application_icons_command(request, open_with.listing_icons());
                self.retract_global_error(GlobalErrorSource::Launch);
                icons
            }
            Err(error) => {
                let fallback_error = open_with.fallback_error().map(str::to_owned);
                self.open_with = None;
                self.show_global_error_from(
                    GlobalErrorSource::Launch,
                    open_with_error_with_fallback(fallback_error.as_deref(), &error),
                );
                Task::none()
            }
        }
    }

    fn change_open_with_query(&mut self, query: String) -> Task<Message> {
        let Some(open_with) = &mut self.open_with else {
            return Task::none();
        };
        if open_with.change_query(query) {
            other_applications_command(open_with.request())
        } else {
            Task::none()
        }
    }

    fn launch_open_with(
        &mut self,
        (launch, default_for): (ApplicationLaunch, Option<String>),
    ) -> Task<Message> {
        let Some(open_with) = self.open_with.take() else {
            return Task::none();
        };
        self.retract_global_error(GlobalErrorSource::Launch);
        open_with_launch_command(
            open_with.into_paths(),
            launch,
            default_for,
            self.terminal_emulator.clone(),
        )
    }

    fn prepare_open_with_floating_state(&mut self) {
        self.context_menu = None;
        self.archive_creation = None;
        self.archive_extraction = None;
        self.operation_queue.close_panel();
        let _ = self.cancel_address_editing();
        self.clear_pointer_driven_interaction_state();
        self.shortcut_capture = None;
    }
}

pub(crate) fn open_with_query_input_id() -> iced::widget::Id {
    iced::widget::Id::new("open-with-query-input")
}

fn open_with_error_with_fallback(fallback_error: Option<&str>, open_with_error: &str) -> String {
    match fallback_error {
        Some(fallback_error) => format!("{fallback_error}; {open_with_error}"),
        None => open_with_error.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use iced::Point;

    use super::*;
    use crate::app::column_resize::ColumnResizeDrag;
    use crate::config::ui_thread_startup_config;
    use crate::model::{
        FileDragNativeDndState, FileDragPhase, FileDragState, PaneDragState, SelectionMarquee,
        SelectionMarqueePhase, SelectionMarqueeSource, SidebarBookmarkDragState,
        SidebarBookmarkDropSlot, TabDragMode, TabDragState,
    };

    #[test]
    fn open_with_clears_pointer_driven_interaction_state() {
        let (mut browser, _) = FileBrowser::new(ui_thread_startup_config());
        let path = PathBuf::from("/workspace/file.txt");

        let _ = browser.start_sidebar_resize_drag();
        browser.column_resize_drag = Some(ColumnResizeDrag {
            column_index: 0,
            cursor_start_x: 0.0,
            width_start: 240.0,
        });
        browser.tab_drag = Some(TabDragState {
            source_pane_id: browser.active_pane_id(),
            tab_id: browser.active_tab_id(),
            phase: FileDragPhase::Dragging,
            mode: TabDragMode::Reorder,
            split_target: None,
        });
        browser.pane_drag = Some(PaneDragState {
            source_pane_id: browser.active_pane_id(),
            phase: FileDragPhase::Dragging,
            target: None,
        });
        browser.file_drag = Some(FileDragState {
            gesture_id: crate::model::FileDragGestureId(1),
            source_pane_id: browser.active_pane_id(),
            source_tab_id: browser.active_tab_id(),
            sources: crate::model::FileDragSources::Fixed(
                browser.dragged_paths_of(vec![path.clone()]),
            ),
            pressed_path: path.clone(),
            bookmark_source: None,
            stationary_action: crate::model::FileDragStationaryAction::SelectionOnly,
            phase: FileDragPhase::Dragging,
            native_dnd: FileDragNativeDndState::NotRequested,
            column_directories_snapshot: Vec::new(),
            press_origin: iced::Point::ORIGIN,
            preview_entries: Vec::new(),
            wayland_drag_icon: None,
        });
        browser.selection_marquee = Some(SelectionMarquee {
            gesture_origin: Point::new(0.0, 0.0),
            start: Point::new(0.0, 0.0),
            current: Point::new(10.0, 10.0),
            source: SelectionMarqueeSource::PaneBlank,
            phase: SelectionMarqueePhase::Selecting,
            scroll_anchor: crate::model::SelectionMarqueeScrollAnchor::List {
                pane_id: browser.active_pane_id(),
                offset_y: 0.0,
            },
            base_selection: Default::default(),
            preserve_existing: false,
        });
        browser.drag_selection_anchor = Some(path.clone());
        browser.sidebar_bookmark_drag = Some(SidebarBookmarkDragState {
            path: path.clone(),
            origin: Point::new(0.0, 0.0),
            source_index: 0,
            phase: FileDragPhase::Dragging,
            order_changed: false,
        });
        browser.sidebar_bookmark_drop_slot = Some(SidebarBookmarkDropSlot::Insert { index: 0 });

        let _ = browser.update_open_with(OpenWithMessage::Requested(path));

        assert!(browser.tab_drag.is_none());
        assert!(browser.pane_drag.is_none());
        assert!(browser.file_drag.is_none());
        assert!(browser.selection_marquee.is_none());
        assert!(browser.drag_selection_anchor.is_none());
        assert!(browser.sidebar_bookmark_drag.is_none());
        assert!(browser.sidebar_bookmark_drop_slot.is_none());
        assert!(browser.sidebar_resize_drag.is_none());
        assert!(browser.column_resize_drag.is_none());
    }
}
