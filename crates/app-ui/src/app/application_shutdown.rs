use crate::task::Task;
use bennu_state::{
    PreferencesChange, StateDatabase, StoredApplicationShutdown, StoredBrowserSessionShutdown,
};
use bennu_ui_types::window;

use super::actions::PreparedStep;
use super::file_operations::queue_finish;
use super::finished_operation::FinishedOperation;
use super::transfer::TransferMessage;
use super::FileBrowser;
use crate::command_line::{ApplicationLaunchRequest, ExplicitWorkspace};
use crate::commands::commit_application_shutdown_command;
use crate::config;
use crate::model::{snapshot_to_stored, Message};
use crate::startup_trace;
use desktop_linux::DesktopActivationEvent;

pub(super) enum ApplicationShutdownPhase {
    /// 主窗口还没有人要过，只开着编辑窗口（`bennu --edit`）。没有什么要收尾的。
    NotOpened,
    Running,
    ClosingWindows,
    Draining(Box<ApplicationShutdownDrain>),
    ExitRequested,
}

pub(super) struct ApplicationShutdownDrain {
    store: Option<StateDatabase>,
    commit: Option<StoredApplicationShutdown<config::StoredUserPreferences>>,
    persistence_started: bool,
}

impl ApplicationShutdownPhase {
    pub(super) fn is_running(&self) -> bool {
        matches!(self, Self::Running)
    }

    pub(super) fn is_not_opened(&self) -> bool {
        matches!(self, Self::NotOpened)
    }

    #[cfg(test)]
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
            ApplicationShutdownPhase::NotOpened
                | ApplicationShutdownPhase::ClosingWindows
                | ApplicationShutdownPhase::Draining(_)
        )
    }

    /// 窗口不用在这里关：外壳照 [`Self::main_window_open`]、预览状态报窗口，不报的就收掉。
    pub(super) fn begin_application_shutdown(&mut self) -> Task<Message> {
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
        let active_task_ids = self.operation_queue.active_task_ids();
        // 暂停着的接着做：窗口关了就没人能点继续，留着只会让进程永远等下去。
        for &task_id in &active_task_ids {
            self.operation_queue.resume(task_id);
        }
        startup_trace::record_application_shutdown_plan(active_task_ids.len());
        startup_trace::mark("shutdown_state_captured");

        self.cancel_work_for_application_shutdown();
        self.pending_user_preferences_save = None;
        self.pending_browser_session_save = false;
        // 边上的窗口各走自己的收尾（取消二维码会话、停掉还在读的属性……），界面线程跟着关窗口、退出。设置窗口
        // 拖过的大小和关窗口一起记下来。
        let open_side_windows = crate::tondo_windows::WindowsSnapshot::of(self)
            .map_or_else(Vec::new, |snapshot| snapshot.open_windows());
        let mut close_commands: Vec<_> = open_side_windows
            .into_iter()
            .map(|window| self.close_side_window(window))
            .collect();
        self.tondo_windows = None;
        // 预览窗口走自己的关闭收尾（内容还给面板……），不只丢掉 id。
        if self.preview_engine.preview_window.is_some() {
            close_commands.push(self.close_preview_window());
        }
        startup_trace::mark("shutdown_operation_quiescence_requested");

        self.application_shutdown_phase =
            ApplicationShutdownPhase::Draining(Box::new(ApplicationShutdownDrain {
                store,
                commit: Some(StoredApplicationShutdown {
                    browser_session,
                    user_preferences,
                    folder_displays: self.folder_displays.take_unsaved(),
                }),
                persistence_started: false,
            }));
        let unanswered = self.leave_transfers_to_background();
        close_commands.push(self.watch_background_transfers());
        // 没做完的任务还在时这一下什么都不发，最后一个做完时再发。
        close_commands.push(self.exit_after(unanswered));
        Task::batch(close_commands)
    }

    pub(super) fn accept_application_window_closed(&mut self, window: window::Id) -> Task<Message> {
        if !self.application_shutdown_phase.is_running() {
            return Task::none();
        }
        if window == self.main_window {
            return self.begin_application_shutdown();
        }
        self.close_auxiliary_window(window)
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

    pub(super) fn accept_application_shutdown_folder_displays_saved(
        &mut self,
        outcome: Result<(), String>,
    ) -> Task<Message> {
        self.folder_displays.finish_saving();
        if let Err(error) = outcome {
            tracing::warn!(
                target: "app_ui::shutdown",
                error = %error,
                "an in-flight folder display save failed before final shutdown persistence"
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
        finished: FinishedOperation,
    ) -> Task<Message> {
        let FinishedOperation {
            operation,
            completion,
            landing,
            ..
        } = finished;
        let finish = queue_finish(&completion, landing);
        let Some(terminal_status) = self.operation_queue.finish(task_id, finish) else {
            return Task::none();
        };
        let notification =
            self.finished_task_notification(task_id, &operation, terminal_status, &completion);
        let next = self.accept_finished_task(task_id, completion);
        // 改标签一批接一批：这一批完了轮到下一批。
        let queued = self.launch_ready_driver();
        self.exit_after(Task::batch([notification, next, queued]))
    }

    /// 主窗口关了、编辑窗口还开着时程序没退：再次启动照样重开主窗口。最后一个编辑窗口关了才收尾。
    pub(super) fn accept_article_closed_without_main_window(&mut self) -> Task<Message> {
        self.articles_open -= 1;
        if self.articles_open == 0 && self.application_shutdown_phase.is_not_opened() {
            self.application_shutdown_phase = ApplicationShutdownPhase::ExitRequested;
        }
        self.start_application_shutdown_persistence()
    }

    /// 动作做了一半关的窗口：剩下的步骤接着做，和窗口开着一样。
    pub(super) fn accept_application_shutdown_action_step(
        &mut self,
        run_id: u64,
        prepared: PreparedStep,
    ) -> Task<Message> {
        let next = self.accept_action_step(run_id, prepared);
        self.exit_after(next)
    }

    pub(super) fn accept_application_shutdown_transfer(
        &mut self,
        message: TransferMessage,
    ) -> Task<Message> {
        let next = self.accept_background_transfer(message);
        self.exit_after(next)
    }

    /// 通知发出去之后再提交、退出：先退出的话通知可能还没送到桌面。
    fn exit_after(&mut self, last_words: Task<Message>) -> Task<Message> {
        last_words.chain(self.start_application_shutdown_persistence())
    }

    /// 后台做任务时又有人要窗口（再次启动、文件管理器总线请求、`--box`）：在这个进程里重开主窗口，
    /// 回到平常的运行状态，标签、窗格照关之前的样子，窗口建好之后照常处理这条请求。
    /// 已经开始最后保存时不管：马上就退出了。
    pub(super) fn accept_desktop_activation_in_background(
        &mut self,
        event: DesktopActivationEvent,
    ) -> Task<Message> {
        match &self.application_shutdown_phase {
            ApplicationShutdownPhase::NotOpened => {}
            ApplicationShutdownPhase::Draining(drain) if !drain.persistence_started => {}
            ApplicationShutdownPhase::Draining(_)
            | ApplicationShutdownPhase::Running
            | ApplicationShutdownPhase::ClosingWindows
            | ApplicationShutdownPhase::ExitRequested => return Task::none(),
        }
        match event {
            DesktopActivationEvent::EditFiles(paths, startup_id) => {
                self.edit_articles(paths, startup_id.activation_token().map(str::to_owned))
            }
            DesktopActivationEvent::HideMainWindow => Task::none(),
            DesktopActivationEvent::ShownFoldersRequested(reply) => {
                reply.send(Vec::new());
                Task::none()
            }
            event if self.application_shutdown_phase.is_not_opened() => {
                self.open_main_window_after_all(event)
            }
            event => self.reopen_main_window(event),
        }
    }

    /// 一直只开着编辑窗口，现在有人要主窗口了：照平常启动，要看哪里照这条请求。
    fn open_main_window_after_all(&mut self, activation: DesktopActivationEvent) -> Task<Message> {
        self.application_shutdown_phase = ApplicationShutdownPhase::Running;
        match activation {
            DesktopActivationEvent::MergeWorkspace(workspace, _) => {
                self.application_launch_request = ApplicationLaunchRequest::ExplicitWorkspace(
                    ExplicitWorkspace::from_desktop_workspace(workspace),
                );
            }
            // 窗口刚开，本来就在前面。
            DesktopActivationEvent::FocusMainWindow(_)
            | DesktopActivationEvent::ToggleMainWindow(_) => {}
            event => self.waiting_activations.push(event),
        }
        self.startup_tasks()
    }

    /// 关窗口时攒下的最后保存丢掉：再关一次时重新取。关闭时取消了目录加载，看得见的窗格重读。
    fn reopen_main_window(&mut self, activation: DesktopActivationEvent) -> Task<Message> {
        self.application_shutdown_phase = ApplicationShutdownPhase::Running;
        self.main_window = window::Id::unique();
        self.focused_window = self.main_window;
        self.preview_engine.owner_window = Some(self.main_window);
        self.take_new_transfers_again();
        Task::batch([
            Task::done(Message::DesktopActivationReceived(activation)),
            self.reload_visible_panes(),
        ])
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
        // 窗口早就不报了，这一步以后也不再「还在忙」，平台跟着退出。
        Task::none()
    }

    fn start_application_shutdown_persistence(&mut self) -> Task<Message> {
        let ApplicationShutdownPhase::Draining(drain) = &mut self.application_shutdown_phase else {
            return Task::none();
        };
        // 动作在两步之间时队列是空的，活还没完。
        if drain.persistence_started
            || self.operation_queue.has_active_task()
            || self.action_runs.has_active()
            || self.transfer_tasks.has_unfinished()
            || self.articles_open > 0
            || self.user_preferences_save_in_flight
            || self.folder_displays.is_saving()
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
        self.focused_side_window = None;
        // 收尾中点通知已经没人接：收掉。
        for message in &mut self.incoming_messages {
            message.notification = None;
        }
        self.forget_search_interaction();
        self.invalidate_startup_directory_validation();
        for pane in &mut self.panes {
            pane.stop_reading();
        }
        self.directory_metadata_in_flight.clear();
        self.clear_file_properties_state();
        self.archive_creation = None;
        self.archive_extraction = None;
        // 停着等回答的任务都接着跑了，还放不下会再说一次。
        self.space_shortage.clear();
        self.preview_engine.clear_preview();
        self.preview_engine.pending_preview_resize = None;
    }
}

#[cfg(test)]
mod tests;
