use std::collections::{BTreeSet, HashSet};

use bennu_state::{
    PreferencesChange, StateDatabase, StoredApplicationShutdown, StoredBrowserSessionShutdown,
};
use bennu_ui_types::window;
use crate::task::{Task, UiTask};

use super::file_operations::queue_finish_from_completion;
use super::FileBrowser;
use crate::commands::commit_application_shutdown_command;
use crate::config;
use crate::model::{snapshot_to_stored, Message};
use crate::startup_trace;
use desktop_linux::DesktopActivationEvent;
use file_operations::FileOperationCompletion;

enum ShutdownWindowFact {
    CloseRequired,
    AlreadyClosed(window::Id),
}

pub(super) enum ApplicationShutdownPhase {
    Running,
    ClosingWindows,
    Draining(Box<ApplicationShutdownDrain>),
    ExitRequested,
}

pub(super) struct ApplicationShutdownDrain {
    waiting_for_operation_ids: BTreeSet<u64>,
    store: Option<StateDatabase>,
    commit: Option<StoredApplicationShutdown<config::StoredUserPreferences>>,
    persistence_started: bool,
    pending_window_ids: HashSet<window::Id>,
}

impl ApplicationShutdownPhase {
    pub(super) fn is_running(&self) -> bool {
        matches!(self, Self::Running)
    }

    pub(super) fn is_draining(&self) -> bool {
        matches!(self, Self::Draining(_))
    }
}

impl FileBrowser {
    /// 主窗口开着：用户关了它（收尾开始了）就不再开着，没做完的任务在后台接着做；后台时又有人要窗口（再次启动）
    /// 会回到开着（`reopen_main_window`）。
    pub(crate) fn main_window_open(&self) -> bool {
        self.application_shutdown_phase.is_running()
    }

    /// 窗口关了，还在后台做完任务、存设置：还不能退出。
    pub(crate) fn working_in_background(&self) -> bool {
        matches!(
            self.application_shutdown_phase,
            ApplicationShutdownPhase::ClosingWindows | ApplicationShutdownPhase::Draining(_)
        )
    }

    pub(super) fn begin_application_shutdown(&mut self) -> Task<Message> {
        self.start_application_shutdown(ShutdownWindowFact::CloseRequired)
    }

    fn start_application_shutdown(&mut self, window_fact: ShutdownWindowFact) -> Task<Message> {
        if !self.application_shutdown_phase.is_running() {
            return Task::none();
        }
        startup_trace::mark("close_request_received");
        self.application_shutdown_phase = ApplicationShutdownPhase::ClosingWindows;

        let browser_session = if self.should_save_browser_session() {
            snapshot_to_stored(self.browser_session_snapshot())
                .map(StoredBrowserSessionShutdown::Persist)
                .unwrap_or(StoredBrowserSessionShutdown::Skip)
        } else {
            StoredBrowserSessionShutdown::Skip
        };
        let store = self.state_database.clone();
        let user_preferences_need_final_commit = store.is_some()
            || self.user_preferences_save_in_flight
            || self.pending_user_preferences_save.is_some();
        // 启动时原设置读不了或没能备份：退出时也不能写回覆盖它。
        let user_preferences_writable =
            self.user_preferences_persistence == config::SettingsPersistence::Writable;
        let user_preferences = (user_preferences_need_final_commit && user_preferences_writable)
            .then(|| {
                config::stored_change(&PreferencesChange {
                    seen: self.user_preferences_seen.clone(),
                    current: self.user_config.user_preferences(),
                })
            });
        // 还没做完的任务（复制、移动……）在后台做完再退出，窗口照关：用户关窗口是不想看了，
        // 不是想丢掉做了一半的复制。每个做完照常发桌面通知。
        let waiting_for_operation_ids = self.operation_queue.active_task_ids();
        // 暂停着的接着做：窗口关了就没人能点继续，留着只会让进程永远等下去。
        for &task_id in &waiting_for_operation_ids {
            self.operation_queue.resume(task_id);
        }
        startup_trace::record_application_shutdown_plan(waiting_for_operation_ids.len());
        startup_trace::mark("shutdown_state_captured");

        self.cancel_work_for_application_shutdown();
        self.pending_user_preferences_save = None;
        self.pending_browser_session_save = false;
        // 拖放线程借着主窗口的面和连接：先等它退完，再关主窗口。
        self.wayland_dnd = None;
        // 用 Tondo 画的窗口不是 iced 的窗口，不用等：各走自己的收尾（取消二维码会话、停掉还在读的属性……），
        // 界面线程跟着关窗口、退出。设置窗口拖过的大小和关窗口一起记下来。
        let open_side_windows = crate::tondo_windows::WindowsSnapshot::of(self)
            .map_or_else(Vec::new, |snapshot| snapshot.open_windows());
        let mut close_commands: Vec<_> = open_side_windows
            .into_iter()
            .map(|window| self.close_side_window(window))
            .collect();
        self.tondo_windows = None;
        let mut pending_window_ids = HashSet::new();
        // 预览窗口走自己的关闭收尾（内容还给面板……），不只丢掉 id。
        if let Some(window) = self.preview_engine.preview_window {
            pending_window_ids.insert(window);
            close_commands.push(self.close_preview_window());
        }
        if !matches!(window_fact, ShutdownWindowFact::AlreadyClosed(window) if window == self.main_window)
        {
            pending_window_ids.insert(self.main_window);
            close_commands.push(Task::window(
                self.main_window,
                crate::ui_request::WindowRequest::Close,
            ));
        }
        startup_trace::mark("window_close_dispatched");
        startup_trace::mark("shutdown_operation_quiescence_requested");

        let waiting_is_empty = waiting_for_operation_ids.is_empty();
        let pending_windows_are_empty = pending_window_ids.is_empty();
        self.application_shutdown_phase =
            ApplicationShutdownPhase::Draining(Box::new(ApplicationShutdownDrain {
                waiting_for_operation_ids,
                store,
                commit: Some(StoredApplicationShutdown {
                    browser_session,
                    user_preferences,
                }),
                persistence_started: false,
                pending_window_ids,
            }));
        if waiting_is_empty {
            startup_trace::mark("shutdown_operation_quiescence_finished");
        }
        if pending_windows_are_empty {
            startup_trace::mark("window_close_commands_completed");
            // 没有要等着关的窗口：剩下的只有记设置窗口大小那一件，和关机提交一起发。
            return Task::batch([
                Task::batch(close_commands),
                self.start_application_shutdown_persistence(),
            ]);
        }
        let close_task = Task::batch(close_commands);
        close_task.chain(Task::done(Message::ApplicationWindowCloseCommandsFinished))
    }

    pub(super) fn accept_application_window_close_commands_finished(&mut self) -> Task<Message> {
        let ApplicationShutdownPhase::Draining(drain) = &mut self.application_shutdown_phase else {
            return Task::none();
        };
        if drain.pending_window_ids.is_empty() {
            return Task::none();
        }
        drain.pending_window_ids.clear();
        startup_trace::mark("window_close_commands_completed");
        self.start_application_shutdown_persistence()
    }

    pub(super) fn accept_application_window_closed(&mut self, window: window::Id) -> Task<Message> {
        if self.application_shutdown_phase.is_running() {
            if window == self.main_window {
                return self.start_application_shutdown(ShutdownWindowFact::AlreadyClosed(window));
            }
            return self.close_auxiliary_window(window);
        }
        let ApplicationShutdownPhase::Draining(drain) = &mut self.application_shutdown_phase else {
            return Task::none();
        };
        if !drain.pending_window_ids.remove(&window) || !drain.pending_window_ids.is_empty() {
            return Task::none();
        }
        startup_trace::mark("window_close_commands_completed");
        self.start_application_shutdown_persistence()
    }

    pub(super) fn accept_application_shutdown_user_preferences_saved(
        &mut self,
        outcome: Result<config::UserPreferences, String>,
    ) -> Task<Message> {
        self.user_preferences_save_in_flight = false;
        if let Err(error) = outcome {
            tracing::warn!(
                target: "app_ui::shutdown",
                error = %error,
                "an in-flight user preferences save failed before final shutdown persistence"
            );
        }
        self.start_application_shutdown_persistence()
    }

    pub(super) fn accept_application_shutdown_browser_session_saved(
        &mut self,
        outcome: Result<(), String>,
    ) -> Task<Message> {
        let outcome = self.record_browser_session_save_outcome(outcome);
        if let Err(error) = outcome {
            tracing::warn!(
                target: "app_ui::shutdown",
                error = %error,
                "an in-flight browser session save failed before final shutdown persistence"
            );
        }
        self.start_application_shutdown_persistence()
    }

    pub(super) fn accept_application_shutdown_operation_finished(
        &mut self,
        task_id: u64,
        completion: FileOperationCompletion,
    ) -> Task<Message> {
        let is_waiting = matches!(
            &self.application_shutdown_phase,
            ApplicationShutdownPhase::Draining(drain)
                if drain.waiting_for_operation_ids.contains(&task_id)
        );
        if !is_waiting {
            return Task::none();
        }
        let operation = self.operation_queue.operation(task_id).cloned();
        let notification = match (
            operation,
            self.operation_queue
                .finish(task_id, queue_finish_from_completion(&completion)),
        ) {
            (Some(operation), Some(terminal_status)) => {
                self.file_operation_notification_command(&operation, terminal_status, &completion)
            }
            _ => Task::none(),
        };

        let ApplicationShutdownPhase::Draining(drain) = &mut self.application_shutdown_phase else {
            return notification;
        };
        drain.waiting_for_operation_ids.remove(&task_id);
        if !drain.waiting_for_operation_ids.is_empty() {
            return notification;
        }
        startup_trace::mark("shutdown_operation_quiescence_finished");
        // 通知发出去之后再提交、退出：先退出的话通知可能还没送到桌面。
        notification.chain(self.start_application_shutdown_persistence())
    }

    /// 后台做任务时又有人要窗口（再次启动、文件管理器总线请求、`--box`）：在这个进程里重开主窗口，
    /// 回到平常的运行状态，标签、窗格照关之前的样子，窗口建好之后照常处理这条请求。
    /// 已经开始最后保存时不管：马上就退出了。
    pub(super) fn accept_desktop_activation_in_background(
        &mut self,
        event: DesktopActivationEvent,
    ) -> Task<Message> {
        let ApplicationShutdownPhase::Draining(drain) = &self.application_shutdown_phase else {
            return Task::none();
        };
        if drain.persistence_started {
            return Task::none();
        }
        match event {
            DesktopActivationEvent::HideMainWindow => Task::none(),
            DesktopActivationEvent::ShownFoldersRequested(reply) => {
                reply.send(Vec::new());
                Task::none()
            }
            event => self.reopen_main_window(event),
        }
    }

    /// 关窗口时攒下的最后保存丢掉：再关一次时重新取。关闭时取消了目录加载，看得见的窗格重读。
    fn reopen_main_window(&mut self, activation: DesktopActivationEvent) -> Task<Message> {
        self.application_shutdown_phase = ApplicationShutdownPhase::Running;
        let (main_window, open_main_window) =
            Self::open_main_window(self.window_icon_appearance, Some(activation));
        self.main_window = main_window;
        self.focused_window = main_window;
        self.preview_engine.owner_window = Some(main_window);
        Task::batch([open_main_window, self.reload_visible_panes()])
    }

    /// 窗口关了以后任务问「空间不够」：没有人能回答了，这个任务还一个字节都没写，取消它。
    pub(super) fn accept_application_shutdown_space_shortage(
        &mut self,
        task_id: u64,
    ) -> Task<Message> {
        self.operation_queue.cancel(task_id);
        Task::none()
    }

    pub(super) fn accept_application_shutdown_persisted(
        &mut self,
        outcome: Result<(), String>,
    ) -> Task<Message> {
        let ApplicationShutdownPhase::Draining(drain) = &self.application_shutdown_phase else {
            return Task::none();
        };
        if !drain.persistence_started {
            return Task::none();
        }
        match outcome {
            Ok(()) => startup_trace::mark("shutdown_persistence_finished"),
            Err(error) => {
                startup_trace::mark("shutdown_persistence_failed");
                tracing::error!(
                    target: "app_ui::shutdown",
                    error = %error,
                    "application shutdown persistence failed"
                );
            }
        }
        self.application_shutdown_phase = ApplicationShutdownPhase::ExitRequested;
        startup_trace::mark("iced_exit_requested");
        Task::ui(crate::ui_request::UiRequest::Exit)
    }

    fn start_application_shutdown_persistence(&mut self) -> Task<Message> {
        let ApplicationShutdownPhase::Draining(drain) = &mut self.application_shutdown_phase else {
            return Task::none();
        };
        if drain.persistence_started
            || !drain.pending_window_ids.is_empty()
            || !drain.waiting_for_operation_ids.is_empty()
            || self.user_preferences_save_in_flight
            || self.browser_session_saves_in_flight > 0
        {
            return Task::none();
        }
        let Some(commit) = drain.commit.take() else {
            return Task::none();
        };
        drain.persistence_started = true;
        startup_trace::mark("shutdown_persistence_started");
        commit_application_shutdown_command(drain.store.take(), commit)
    }

    fn cancel_work_for_application_shutdown(&mut self) {
        self.system_focused_window = None;
        self.maximized_windows.clear();
        self.forget_search_interaction();
        self.invalidate_startup_directory_validation();
        for pane in &mut self.panes {
            if let Some(cancellation) = pane.directory_load_cancel.take() {
                cancellation.cancel();
            }
            for expanded in pane
                .tabs
                .iter_mut()
                .flat_map(|tab| tab.expanded_directories.values_mut())
            {
                if let Some(cancellation) = expanded.load_cancel.take() {
                    cancellation.cancel();
                }
            }
        }
        self.directory_metadata_in_flight.clear();
        self.clear_file_properties_state();
        self.archive_creation = None;
        self.archive_extraction = None;
        self.cancel_file_drag_interaction();
        self.preview_engine.clear_preview();
        self.preview_engine.pending_preview_resize = None;
    }
}

#[cfg(test)]
mod tests;
