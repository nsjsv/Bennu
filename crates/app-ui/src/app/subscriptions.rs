//! 一直听着的外面的消息：文件夹变化、设备、剪贴板、定时。

use std::sync::Arc;
use std::time::Duration;

use bennu_preview::animated_image_preview::animated_image_preview_subscription;
use bennu_preview::engine::{audio_preview_tick_subscription, video_preview_tick_subscription};
use bennu_preview::video_preview::video_preview_subscription;
use bennu_theme::file_icons::FileIconStyle;

use crate::app::runtime::{
    desktop_activation_subscription, directory_watch_subscription, icon_theme_subscription,
    known_tags_subscription, matugen_colors_subscription, properties_watch_subscription,
    state_database_subscription, storage_change_subscription, system_mode_subscription,
};
use crate::config;
use crate::model::Message;
use crate::subscription::Subscription;

use super::{actions, transfer, transfer_service, FileBrowser};

const SEARCH_SERVICE_STATUS_REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const APPLICATION_LOG_REFRESH_INTERVAL: Duration = Duration::from_secs(5);

fn color_subscriptions() -> [Subscription<Message>; 2] {
    [
        matugen_colors_subscription(config::matugen_theme_file_path()),
        system_mode_subscription(),
    ]
}

impl FileBrowser {
    pub(super) fn desktop_activation_subscription(&self) -> Option<Subscription<Message>> {
        let runtime = self.file_manager_activation.as_ref()?;
        Some(desktop_activation_subscription(Arc::clone(runtime)))
    }

    /// 接收端只能取一次的流：窗口关了、活还在后台做时也留着。扔了再开窗口就接不上：收不到再次启动，终端不动，
    /// LocalSend 收不到东西。
    fn single_use_subscriptions(&self) -> Vec<Subscription<Message>> {
        let mut subscriptions = vec![
            self.terminal_events_subscription(),
            self.local_send_inbox.subscription(),
        ];
        subscriptions.extend(self.desktop_activation_subscription());
        // 常驻 LocalSend 服务事件：单流常驻，服务重启换代时重挂。
        if let Some(runtime) = &self.transfer_runtime {
            subscriptions.push(transfer_service::local_send_event_subscription(
                runtime.generation,
                runtime.events.share(),
            ));
        }
        subscriptions
    }

    pub(crate) fn subscription(&self) -> Subscription<Message> {
        if !self.application_shutdown_phase.is_running() {
            // 没有主窗口时编辑窗口照样跟着系统换深浅色。
            let editing = self.articles_open > 0 || self.application_shutdown_phase.is_not_opened();
            let colors = match editing {
                true => color_subscriptions().into(),
                false => Vec::new(),
            };
            // 驱动者是 Task::stream 命令,已脱离订阅生命周期,排空期间
            // 无需为它们保留订阅;终态消息照常送达 update 的排空分支。
            let kept = match self.working_in_background() {
                true => self.single_use_subscriptions(),
                false => Vec::new(),
            };
            return Subscription::batch(kept.into_iter().chain(colors));
        }

        let mut subscriptions: Vec<Subscription<Message>> = self
            .tondo_windows
            .as_ref()
            .map(|windows| windows.subscription())
            .into_iter()
            .collect();
        subscriptions.extend(self.single_use_subscriptions());
        if let Some(runtime) = &self.transfer_runtime {
            if self.waits_for_receiver_lock() {
                subscriptions.push(transfer::receiver_lock_subscription());
            }
            if self.shows_device_list() {
                subscriptions.push(transfer_service::device_list_watch_subscription(
                    runtime.generation,
                    runtime.handle.device_list_watch(),
                ));
            }
        }
        subscriptions.push(storage_change_subscription());
        subscriptions.extend(self.network_neighborhood_subscriptions());
        subscriptions.extend(color_subscriptions());
        subscriptions.extend(self.update_check_subscription());
        if self.user_config.file_icon_style == FileIconStyle::System {
            subscriptions.push(icon_theme_subscription());
        }

        let include_hidden = self.options.include_hidden;
        let revealing = self.directories_listing_revealed_entries();
        subscriptions.extend(self.watched_directories().into_iter().map(|directory| {
            let passes_hidden = include_hidden || revealing.contains(directory.as_path());
            directory_watch_subscription(directory, passes_hidden)
        }));

        if self.settings_window.is_some()
            && self.selected_settings_category == crate::model::SettingsCategory::Index
            && !self.search_service.is_off()
        {
            subscriptions.push(
                Subscription::every(SEARCH_SERVICE_STATUS_REFRESH_INTERVAL)
                    .map(|_| Message::SearchServiceStatusRefreshRequested),
            );
        }

        if self.settings_window.is_some()
            && matches!(
                self.settings_subpage,
                Some(crate::model::SettingsSubpage::Logs)
            )
        {
            subscriptions.push(
                Subscription::every(APPLICATION_LOG_REFRESH_INTERVAL)
                    .map(|_| Message::ApplicationLogsRefreshRequested),
            );
        }

        if let Some(properties) = &self.properties {
            subscriptions.extend(
                properties
                    .watched_directories()
                    .into_iter()
                    .map(properties_watch_subscription),
            );
        }

        if self.has_trash_tab() {
            subscriptions.extend(
                // 回收站列表来自快照，任何变化都要重拉快照。
                file_core::trash_bin::trash_watch_directories()
                    .into_iter()
                    .map(|directory| directory_watch_subscription(directory, true)),
            );
        }

        // 拿其他 Bennu 进程改的设置:状态库有写入时重新读。
        if let Some(database) = self.state_database.as_ref() {
            subscriptions.push(state_database_subscription(database.path().to_path_buf()));
        }

        if !self.search_service.is_off() {
            subscriptions.push(known_tags_subscription());
        }
        subscriptions.extend(self.git_dir_watch_subscriptions());
        subscriptions.push(actions::action_library_subscription(self.active_language()));
        subscriptions.extend(self.rule_watch_subscriptions());

        if self.preview_engine.audio_preview_is_active() {
            subscriptions.push(Subscription::tondo(
                audio_preview_tick_subscription().map(Message::Preview),
            ));
        }

        // 预览中的文本文件被追加/改写时跟着变；没有文本预览时是空订阅。
        subscriptions.push(Subscription::tondo(
            self.preview_engine
                .text_file_watch_subscription()
                .map(Message::Preview),
        ));
        // 文件夹预览：监视根和展开的文件夹、测量在跑时的读数节拍；不是文件夹时是空订阅。
        subscriptions.push(Subscription::tondo(
            self.preview_engine
                .folder_preview_subscription()
                .map(Message::Preview),
        ));

        if self.preview_engine.video_preview_is_active() {
            subscriptions.push(Subscription::tondo(
                video_preview_tick_subscription().map(Message::Preview),
            ));
        }

        if let Some((path, generation, position)) =
            self.preview_engine.active_animated_image_preview_stream()
        {
            subscriptions.push(Subscription::tondo(
                animated_image_preview_subscription(path, generation, position)
                    .map(Message::Preview),
            ));
        }

        if let Some(segment) = self.preview_engine.active_video_preview_stream() {
            subscriptions.push(Subscription::tondo(
                video_preview_subscription(segment).map(Message::Preview),
            ));
        }

        Subscription::batch(subscriptions)
    }
}
