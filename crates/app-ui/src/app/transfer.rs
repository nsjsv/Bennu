//! 本地文件传输状态机：常驻 LocalSend 服务、二维码下载会话、LocalSend
//! 直推与接收确认 Modal。
//!
//! 职责边界（design.md 阶段 B）：
//! - 常驻服务在 update 上下文同步启动（update 跑在 tokio 运行时里，
//!   见 design.md A0 结论）；`ServiceHandle` 常驻不主动关停，设置变更时重启。
//! - 二维码下载服务是一次性会话：服务句柄随事件转发流存活，窗口关闭通过
//!   `CancellationToken` 收尾；完成/超时由服务自停。
//! - 收藏设备（接收时算信任）只存在 UserConfig 里，改动经 `favorites.rs` 推给服务。

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use futures::{SinkExt, StreamExt};
use local_send::{
    DeviceInfo, LocalSendError, LocalSendService, QrDownloadServer, QrEvent, QrItem, QrSource,
    ReceiveEvent, ReceiverFailure, SendProgress, ServiceEvent, ServiceEvents,
};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use super::transfer_service::{service_config, OnlyReceiver};
use super::FileBrowser;
use crate::config::TransferAcceptMode;
use crate::model::Message;

/// 传输子消息：`Message::Transfer` 的载荷。
#[derive(Debug, Clone)]
pub(crate) enum TransferMessage {
    // ---- 发送：二维码下载会话（R2-R4） ----
    /// 右键「发送到手机」：以当前选中集合开启一次性下载会话。
    SendToPhoneRequested,
    /// 下载服务就绪：携带本机全部候选地址的下载链接，窗口先展示地址列表。
    QrSessionStarted {
        urls: Vec<String>,
    },
    /// 用户点选某个地址：生成该地址对应的二维码。
    QrAddressSelected(usize),
    /// 二维码视图返回地址列表（重新选择手机可达的地址）。
    QrAddressListRequested,
    QrSessionFailed(String),
    QrEvent(QrEvent),
    // ---- 发送：LocalSend 直推（R5） ----
    /// 某个窗口里点了一台设备：把这个窗口要发的东西直接发给它（没东西可发时只检测它）。
    DevicePressed {
        owner: DeviceListOwner,
        device: DeviceInfo,
    },
    /// 某个窗口里按着 Ctrl 点了一台设备（证书指纹）：在这个窗口里勾上 / 取消。
    DeviceToggled {
        owner: DeviceListOwner,
        fingerprint: String,
    },
    /// 某次发送（任务 id）的进度与结果。
    DirectSendProgress {
        task: u64,
        progress: SendProgress,
    },
    DirectSendFinished {
        task: u64,
        alias: String,
        outcome: DirectSendOutcome,
    },
    /// 一批要发的文件准备中（展开文件夹、算校验）。
    BatchProgress {
        batch: u64,
        progress: local_send::PrepareProgress,
    },
    /// None = 准备被取消了。
    BatchPrepared {
        batch: u64,
        files: Option<std::sync::Arc<local_send::PreparedFiles>>,
    },
    DirectSendDetailsToggled(String),
    SendToCheckedPressed(DeviceListOwner),
    CheckedCleared(DeviceListOwner),
    /// 设备行里的 PIN 输入（按证书指纹找这台设备的这次直推）。
    DirectSendPinChanged {
        fingerprint: String,
        value: String,
    },
    DirectSendPinSubmitted(String),
    /// 设备行的"取消"（含 PIN 输入框旁的）：取消这台设备最新的那次发送。
    DirectSendCancelPressed(String),
    /// 任务面板里 LocalSend 行的"取消"、"清除"（任务 id）。
    TaskCancelRequested(u64),
    TaskClearRequested(u64),
    // ---- LocalSend 窗口"设备 | 记录"与传输记录 ----
    LocalSendPageSelected(LocalSendPage),
    HistoryLoaded(Result<Vec<HistoryRecord>, String>),
    /// 写库没成的原因（只记日志：内存里的记录照样在）；None = 写成了。
    HistorySaved(Option<String>),
    HistoryClearPressed,
    HistoryRecordOpened(String),
    // ---- 接收确认（R7） ----
    IncomingAddToFavoritesToggled(bool),
    /// 接收确认换一步（要发的东西 / 对照验证）。
    IncomingStepSelected(IncomingStep),
    /// 用户对照过了、两边一致：记下这台设备并接收。
    IncomingVerifiedAccepted {
        session_id: String,
    },
    /// 不再认为这台设备验证过（证书指纹）。
    VerificationForgotten(String),
    /// 正在发给这台设备时展开 / 收起对照（证书指纹）。
    DirectSendVerificationToggled(String),
    /// 对照时看图标还是看字：收、发共用。
    VerificationLookSelected(VerificationLook),
    /// 主窗口关了以后还等不等。
    Background(BackgroundWait),
    /// 一条传输通知有了结局。
    NotificationAnswered {
        subject: NoticeSubject,
        outcome: Result<Option<desktop_linux::NotificationChoice>, String>,
    },
    IncomingConfirmed {
        session_id: String,
        accept: bool,
    },
    /// 在接收确认上按了 Esc。
    IncomingDismissed,
    // ---- 收到的文字（弹窗里是队首那条） ----
    IncomingMessageCopied,
    IncomingMessageLinkOpened,
    /// 浏览器没打开链接的原因；None = 打开了。
    IncomingMessageLinkFailed(Option<String>),
    IncomingMessageClosed,
    // ---- 常驻服务事件流（R6） ----
    ServiceEvent(ServiceEvent),
    ReceiveEvent(ReceiveEvent),
    /// 设备广播积压丢弃：整体刷新设备表。
    DevicesRefreshRequested,
    /// 设备列表手动刷新按钮：清空快照，服务立刻找一轮整的。
    RefreshDevicesRequested,
    /// 第几代服务的手动刷新那一轮找完了。
    DevicesRefreshed(u64),
    /// 单独检测一台设备（点了它又没东西可发）连完了；结果走服务事件。
    DeviceChecked {
        generation: u64,
        fingerprint: String,
    },
    /// 等到了接收锁：之前在收的 Bennu 进程退出了，这个进程接手接收。
    ReceiverLockTaken(Result<std::sync::Arc<crate::sole_process::SoleProcessLock>, String>),
    /// 接手时前一个进程的接收端口放掉了（或等够了）：按接收角色重启服务。
    ReceiverPortReleased,
    // ---- 设置（R9） ----
    DownloadDirInputChanged(String),
    DownloadDirCommitted,
    DownloadDirChooserPressed,
    DownloadDirChosen(Result<Option<PathBuf>, String>),
    DeviceAliasInputChanged(String),
    DeviceAliasCommitted,
    ReceiveEnabledToggled,
    AcceptModeSelected(TransferAcceptMode),
    ReceivePinToggled,
    ReceivePinInputChanged(String),
    ReceivePinCommitted,
    PortInputChanged(String),
    PortCommitted,
    // ---- LocalSend 窗口 ----
    /// 侧栏入口：打开或聚焦窗口。
    LocalSendWindowRequested,
    ChooserPressed(ChooserTarget),
    LocalSendPathsChosen(Result<Vec<PathBuf>, String>),
    StagedSizesMeasured(HashMap<PathBuf, StagedSize>),
    StagedItemRemoved(PathBuf),
    StagedItemsCleared,
    StagedTabSelected(StagedTab),
    StagedTextChanged(String),
    // ---- 收藏设备 ----
    /// 附近设备行的 ☆。
    FavoritePressed(DeviceInfo),
    /// 收藏行的 ★、设置页"删除"。
    UnfavoritePressed(String),
    FavoriteAliasInputChanged {
        fingerprint: String,
        value: String,
    },
    FavoriteAliasCommitted(String),
    /// 侧栏 LocalSend 下面的设备收起、展开。
    SidebarDevicesFoldToggled,
    /// 侧栏里藏起、放回这台收藏的设备（证书指纹）。
    SidebarDeviceToggled(String),
    AddressForm(AddressFormMessage),
    LinkReceive(LinkReceiveMessage),
}

/// 常驻 LocalSend 服务运行时状态。
pub(crate) struct LocalSendRuntime {
    pub(crate) handle: local_send::ServiceHandle,
    pub(super) events: OnlyReceiver<ServiceEvents>,
    /// 订阅身份代：服务重启后强制重挂事件流，旧流随旧服务关闭而终结。
    pub(crate) generation: u64,
    /// 发现的设备快照（fingerprint 去重，UI 列表直接渲染）。
    pub(crate) devices: Vec<DeviceInfo>,
    /// 本服务的接收端没开起来或已停止的原因：随服务换代重置。
    pub(crate) receiver_failure: Option<ReceiverFailure>,
    pub(crate) search: DeviceSearch,
}

/// 二维码下载会话状态（与传输窗口同生命周期）。
pub(crate) struct TransferSessionState {
    pub(crate) phase: TransferSessionPhase,
    pub(crate) connected: bool,
    pub(crate) bytes_sent: u64,
    pub(crate) speed_bytes_per_second: u64,
    /// 会话终态：服务传完自停（Finished）或空闲超时（TimedOut）。
    pub(crate) finished: Option<QrEvent>,
    last_progress: Option<(u64, Instant)>,
    /// 窗口关闭→流收尾的取消令牌。
    pub(crate) cancel: CancellationToken,
    /// 打开窗口时那批文件：二维码分享它们，点设备"发送"也发它们。
    pub(crate) paths: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TransferSessionPhase {
    Preparing,
    Ready(QrLinks),
    Failed(String),
}

impl FileBrowser {
    /// 启动（或设置变更后重启）常驻 LocalSend 服务。
    ///
    /// update 上下文已进入 tokio runtime（A0 结论）；单测无 runtime 时跳过。
    pub(super) fn start_or_restart_local_send_service(&mut self) {
        // 单测环境没有 tokio runtime：常驻服务只在真实运行时启动。
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        self.claim_receiver_role();
        let previous = self.transfer_runtime.take();
        let generation = previous
            .as_ref()
            .map_or(0, |runtime| runtime.generation + 1);
        let config = service_config(&self.user_config, &self.transfer_receiver_role);
        // 重启交给服务：旧接收端放掉端口后新接收端才绑定。
        let started = match previous {
            Some(previous) => previous
                .handle
                .restart(config, &self.local_send_inbox.inbox),
            None => LocalSendService::start(config, &self.local_send_inbox.inbox),
        };
        match started {
            Ok((handle, events)) => {
                self.transfer_runtime = Some(LocalSendRuntime {
                    handle,
                    events: OnlyReceiver::new(events),
                    generation,
                    devices: Vec::new(),
                    receiver_failure: None,
                    search: DeviceSearch::default(),
                });
            }
            Err(error) => {
                // 启动失败（如无法构造 HTTP 客户端）按一次性全局错误展示。
                self.show_global_error(transfer_service_start_failed(&error));
            }
        }
    }

    /// 右键「发送到手机」入口：以选中集合开启二维码下载会话并打开窗口。
    pub(super) fn begin_qr_transfer_session(&mut self) -> crate::task::Task<Message> {
        let paths = self.outermost_selected_paths();
        if paths.is_empty() {
            // 无操作路径：静默返回（error-handling 规范）。
            return crate::task::Task::none();
        }
        // 一次新的独立请求先终结旧会话（与 Preview 同语义）；窗口开着就提到前面。
        if let Some(previous) = self.transfer_session.take() {
            previous.cancel.cancel();
            self.raise_tondo_window(crate::tondo_windows::SideWindow::SendToPhone);
        }
        let cancel = CancellationToken::new();
        self.transfer_session = Some(TransferSessionState {
            phase: TransferSessionPhase::Preparing,
            connected: false,
            bytes_sent: 0,
            speed_bytes_per_second: 0,
            finished: None,
            last_progress: None,
            cancel: cancel.clone(),
            paths: paths.clone(),
        });
        crate::task::Task::batch([
            self.prepare_auxiliary_window_open(),
            qr_transfer_session_command(self.effective_transfer_device_alias(), paths, cancel),
        ])
    }

    pub(super) fn handle_transfer_message(
        &mut self,
        message: TransferMessage,
    ) -> crate::task::Task<Message> {
        match message {
            TransferMessage::SendToPhoneRequested => self.begin_qr_transfer_session(),
            TransferMessage::QrSessionStarted { urls } => {
                if let Some(session) = &mut self.transfer_session {
                    session.phase = TransferSessionPhase::Ready(QrLinks::new(urls));
                }
                crate::task::Task::none()
            }
            TransferMessage::QrAddressSelected(index) => {
                if let Some(TransferSessionPhase::Ready(links)) = self
                    .transfer_session
                    .as_mut()
                    .map(|session| &mut session.phase)
                {
                    links.choose(index);
                }
                crate::task::Task::none()
            }
            TransferMessage::QrAddressListRequested => {
                if let Some(TransferSessionPhase::Ready(links)) = self
                    .transfer_session
                    .as_mut()
                    .map(|session| &mut session.phase)
                {
                    links.show_addresses();
                }
                crate::task::Task::none()
            }
            TransferMessage::QrSessionFailed(error) => {
                if let Some(session) = &mut self.transfer_session {
                    session.phase = TransferSessionPhase::Failed(error);
                }
                crate::task::Task::none()
            }
            TransferMessage::QrEvent(event) => {
                self.accept_qr_event(event);
                crate::task::Task::none()
            }
            TransferMessage::DevicePressed { owner, device } => self.press_device(owner, device),
            TransferMessage::DeviceToggled { owner, fingerprint } => {
                self.checked_devices.toggle(owner, fingerprint);
                crate::task::Task::none()
            }
            TransferMessage::DirectSendProgress { task, progress } => {
                self.accept_direct_send_progress(task, progress);
                crate::task::Task::none()
            }
            TransferMessage::DirectSendFinished {
                task,
                alias,
                outcome,
            } => self.accept_direct_send_finished(task, &alias, outcome),
            TransferMessage::BatchProgress { batch, progress } => {
                self.accept_batch_progress(batch, progress);
                crate::task::Task::none()
            }
            TransferMessage::BatchPrepared { batch, files } => {
                self.accept_batch_prepared(batch, files)
            }
            TransferMessage::DirectSendDetailsToggled(fingerprint) => {
                self.toggle_direct_send_details(&fingerprint);
                crate::task::Task::none()
            }
            TransferMessage::SendToCheckedPressed(owner) => self.send_to_checked_devices(owner),
            TransferMessage::CheckedCleared(owner) => {
                self.checked_devices.clear(owner);
                crate::task::Task::none()
            }
            TransferMessage::DirectSendPinChanged { fingerprint, value } => {
                self.edit_direct_send_pin(&fingerprint, value);
                crate::task::Task::none()
            }
            TransferMessage::DirectSendPinSubmitted(fingerprint) => {
                self.submit_direct_send_pin(&fingerprint)
            }
            TransferMessage::DirectSendCancelPressed(fingerprint) => {
                self.cancel_latest_send(&fingerprint)
            }
            TransferMessage::TaskCancelRequested(task) => self.cancel_transfer_task(task),
            TransferMessage::LocalSendPageSelected(page) => {
                self.local_send_page = page;
                crate::task::Task::none()
            }
            TransferMessage::HistoryLoaded(outcome) => {
                self.accept_history_loaded(outcome);
                crate::task::Task::none()
            }
            TransferMessage::HistorySaved(error) => {
                if let Some(error) = error {
                    tracing::warn!(
                        target: "app_ui::transfer",
                        event = "localsend_history_save_failed",
                        %error,
                        "could not save the LocalSend transfer history"
                    );
                }
                crate::task::Task::none()
            }
            TransferMessage::HistoryClearPressed => self.clear_transfer_history(),
            TransferMessage::HistoryRecordOpened(id) => self.open_history_record(&id),
            TransferMessage::TaskClearRequested(task) => {
                self.transfer_tasks.clear(task);
                self.close_task_panel_once_empty();
                crate::task::Task::none()
            }
            TransferMessage::IncomingAddToFavoritesToggled(add) => {
                if let Some(incoming) = self.incoming_transfers.front_mut() {
                    incoming.add_to_favorites = add;
                }
                crate::task::Task::none()
            }
            TransferMessage::IncomingConfirmed { session_id, accept } => {
                self.confirm_incoming_transfer(&session_id, accept)
            }
            TransferMessage::IncomingDismissed => self.dismiss_incoming_transfer(),
            TransferMessage::IncomingStepSelected(step) => {
                self.select_incoming_step(step);
                crate::task::Task::none()
            }
            TransferMessage::IncomingVerifiedAccepted { session_id } => {
                self.accept_verified_transfer(&session_id)
            }
            TransferMessage::VerificationForgotten(fingerprint) => {
                self.forget_verified_device(&fingerprint)
            }
            TransferMessage::DirectSendVerificationToggled(fingerprint) => {
                self.toggle_send_verification(fingerprint);
                crate::task::Task::none()
            }
            TransferMessage::VerificationLookSelected(look) => {
                self.verification_look = look;
                crate::task::Task::none()
            }
            TransferMessage::NotificationAnswered { subject, outcome } => {
                self.accept_notification_answer(subject, outcome)
            }
            TransferMessage::IncomingMessageCopied => self.copy_incoming_message(),
            TransferMessage::IncomingMessageLinkOpened => self.open_incoming_message_link(),
            TransferMessage::IncomingMessageLinkFailed(error) => {
                if let Some(error) = error {
                    self.show_global_error(error);
                }
                crate::task::Task::none()
            }
            TransferMessage::IncomingMessageClosed => {
                self.close_incoming_message();
                crate::task::Task::none()
            }
            TransferMessage::ServiceEvent(event) => self.accept_local_send_service_event(event),
            TransferMessage::ReceiveEvent(event) => self.accept_receive_event(event),
            TransferMessage::DevicesRefreshRequested => {
                if let Some(runtime) = self.transfer_runtime.as_mut() {
                    runtime.devices.clear();
                }
                crate::task::Task::none()
            }
            TransferMessage::RefreshDevicesRequested => self.refresh_devices(),
            TransferMessage::ReceiverLockTaken(lock) => self.accept_receiver_lock(lock),
            TransferMessage::ReceiverPortReleased => {
                self.start_or_restart_local_send_service();
                crate::task::Task::none()
            }
            TransferMessage::DevicesRefreshed(generation) => {
                self.accept_devices_refreshed(generation);
                crate::task::Task::none()
            }
            TransferMessage::DeviceChecked {
                generation,
                fingerprint,
            } => {
                self.accept_device_checked(generation, &fingerprint);
                crate::task::Task::none()
            }
            TransferMessage::DownloadDirInputChanged(value) => {
                self.edit_transfer_download_dir(value);
                crate::task::Task::none()
            }
            TransferMessage::DownloadDirCommitted => self.commit_transfer_download_dir(),
            TransferMessage::DownloadDirChooserPressed => settings::download_dir_chooser_command(),
            TransferMessage::DownloadDirChosen(outcome) => {
                self.accept_transfer_download_dir(outcome)
            }
            TransferMessage::DeviceAliasInputChanged(value) => {
                self.transfer_device_alias_input = value;
                crate::task::Task::none()
            }
            TransferMessage::DeviceAliasCommitted => self.commit_transfer_device_alias(),
            TransferMessage::ReceiveEnabledToggled => self.toggle_transfer_receive(),
            TransferMessage::PortInputChanged(value) => {
                self.edit_transfer_port(value);
                crate::task::Task::none()
            }
            TransferMessage::PortCommitted => self.commit_transfer_port(),
            TransferMessage::AcceptModeSelected(mode) => self.select_transfer_accept_mode(mode),
            TransferMessage::ReceivePinToggled => self.toggle_receive_pin(),
            TransferMessage::ReceivePinInputChanged(value) => {
                self.edit_receive_pin(value);
                crate::task::Task::none()
            }
            TransferMessage::ReceivePinCommitted => self.commit_receive_pin(),
            TransferMessage::LocalSendWindowRequested => self.open_local_send_window(),
            TransferMessage::ChooserPressed(target) => local_send_window::chooser_command(target),
            TransferMessage::LocalSendPathsChosen(Ok(paths)) => self.stage_local_send_paths(paths),
            TransferMessage::LocalSendPathsChosen(Err(error)) => {
                self.show_global_error(error);
                crate::task::Task::none()
            }
            TransferMessage::StagedSizesMeasured(sizes) => {
                self.accept_staged_sizes(sizes);
                crate::task::Task::none()
            }
            TransferMessage::StagedItemRemoved(path) => {
                self.remove_staged_item(&path);
                crate::task::Task::none()
            }
            TransferMessage::StagedItemsCleared => {
                if let Some(window) = &mut self.local_send {
                    window.staged.clear();
                }
                crate::task::Task::none()
            }
            TransferMessage::StagedTabSelected(tab) => {
                if let Some(window) = &mut self.local_send {
                    window.tab = tab;
                }
                crate::task::Task::none()
            }
            TransferMessage::StagedTextChanged(text) => {
                if let Some(window) = &mut self.local_send {
                    window.text = text;
                }
                crate::task::Task::none()
            }
            TransferMessage::FavoritePressed(device) => self.favor_device(&device, None),
            TransferMessage::UnfavoritePressed(fingerprint) => self.unfavor_device(&fingerprint),
            TransferMessage::SidebarDevicesFoldToggled => {
                let folded = &mut self.user_config.sidebar_local_send_folded;
                *folded = !*folded;
                self.persist_user_preferences_command()
            }
            TransferMessage::SidebarDeviceToggled(fingerprint) => {
                self.toggle_favorite_in_sidebar(&fingerprint)
            }
            TransferMessage::FavoriteAliasInputChanged { fingerprint, value } => {
                self.edit_favorite_alias(fingerprint, value);
                crate::task::Task::none()
            }
            TransferMessage::FavoriteAliasCommitted(fingerprint) => {
                self.commit_favorite_alias(&fingerprint)
            }
            TransferMessage::AddressForm(message) => self.handle_address_form(message),
            TransferMessage::LinkReceive(message) => self.handle_link_receive(message),
            // 窗口又开着了：用户自己看得见、能取消。
            TransferMessage::Background(_) => crate::task::Task::none(),
        }
    }

    fn accept_qr_event(&mut self, event: QrEvent) {
        let Some(session) = self.transfer_session.as_mut() else {
            return;
        };
        match event {
            QrEvent::Connected => session.connected = true,
            QrEvent::Progress {
                bytes_sent,
                active: _,
            } => {
                // 进度事件 ~1s 节流：直接差分估算速度即可。
                let now = Instant::now();
                if let Some((last_bytes, last_at)) = session.last_progress {
                    let elapsed = now.duration_since(last_at).as_secs_f64();
                    if elapsed > 0.05 && bytes_sent >= last_bytes {
                        session.speed_bytes_per_second =
                            ((bytes_sent - last_bytes) as f64 / elapsed) as u64;
                    }
                }
                session.last_progress = Some((bytes_sent, now));
                session.bytes_sent = bytes_sent;
            }
            QrEvent::Finished | QrEvent::TimedOut => {
                // 服务已自停；窗口保留终态直到用户关闭。
                session.finished = Some(event);
            }
        }
    }

    fn accept_local_send_service_event(
        &mut self,
        event: ServiceEvent,
    ) -> crate::task::Task<Message> {
        match event {
            ServiceEvent::DeviceSeen(device) => {
                let favorite_refresh = self.refresh_favorite_from(&device);
                if let Some(runtime) = self.transfer_runtime.as_mut() {
                    if let Some(existing) = runtime
                        .devices
                        .iter_mut()
                        .find(|existing| existing.fingerprint == device.fingerprint)
                    {
                        *existing = device;
                    } else {
                        runtime.devices.push(device);
                    }
                }
                return favorite_refresh;
            }
            ServiceEvent::DeviceLost(device) => {
                if let Some(runtime) = self.transfer_runtime.as_mut() {
                    runtime
                        .devices
                        .retain(|existing| existing.fingerprint != device.fingerprint);
                }
            }
            ServiceEvent::ReceiverFailed(failure) => {
                // 弹一次；设置页从运行时读原因常驻显示。
                self.show_global_error(settings::receiver_failure_message(&failure));
                if let Some(runtime) = self.transfer_runtime.as_mut() {
                    runtime.receiver_failure = Some(failure);
                }
            }
        }
        crate::task::Task::none()
    }

    fn accept_receive_event(&mut self, event: ReceiveEvent) -> crate::task::Task<Message> {
        match event {
            ReceiveEvent::IncomingRequest {
                device,
                session_id,
                files,
            } => self.begin_incoming_transfer_confirmation(device, session_id, files),
            ReceiveEvent::RequestAccepted {
                session_id,
                device,
                files,
            } => {
                let sender = self.transfer_device_name(&device);
                self.accept_receive_started(session_id, sender, ReceiveSource::LocalSend, files);
                crate::task::Task::none()
            }
            ReceiveEvent::RequestRejected { session_id } => {
                self.accept_request_withdrawn(&session_id)
            }
            ReceiveEvent::ReceiveProgress {
                session_id,
                file_id,
                received,
            } => {
                self.accept_receive_progress(&session_id, &file_id, received);
                crate::task::Task::none()
            }
            ReceiveEvent::ReceiveFinished { session_id, report } => {
                self.finish_receive(&session_id, &report)
            }
            ReceiveEvent::MessageReceived {
                device,
                text,
                lease,
            } => self.accept_incoming_message(device, text, lease),
        }
    }

    /// 传输弹窗（接收确认、收到的文字）要盖在主窗口上：先清掉主窗口同层的输入状态
    /// （菜单、拖拽、框选、地址栏编辑），进行中的重命名照常提交。
    fn prepare_transfer_modal(&mut self) -> crate::task::Task<Message> {
        self.open_with = None;
        self.operation_queue.close_panel();
        self.cancel_address_editing();
        self.commit_rename_if_active()
    }
}

/// 选中集合 → 下载会话条目：目录走 zip 流式，文件直接流式。
async fn qr_items_from_paths(paths: Vec<PathBuf>) -> Vec<QrItem> {
    let mut items = Vec::with_capacity(paths.len());
    for path in paths {
        let display_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let found = tokio::fs::metadata(&path).await;
        let source = if found.is_ok_and(|metadata| metadata.is_dir()) {
            QrSource::Dir(path)
        } else {
            QrSource::File(path)
        };
        items.push(QrItem {
            display_name,
            source,
        });
    }
    items
}

/// 二维码下载会话：服务句柄随流存活，窗口关闭走 cancel 收尾。
fn qr_transfer_session_command(
    computer_name: String,
    paths: Vec<PathBuf>,
    cancel: CancellationToken,
) -> crate::task::Task<Message> {
    crate::task::Task::stream(
        bennu_ui_types::stream::channel(32, async move |mut output| {
            let server = async {
                QrDownloadServer::start(computer_name, qr_items_from_paths(paths).await).await
            };
            let server = tokio::select! {
                _ = cancel.cancelled() => return,
                server = server => server,
            };
            let handle = match server {
                Ok(handle) => handle,
                Err(error) => {
                    let _ = output
                        .send(TransferMessage::QrSessionFailed(error.to_string()))
                        .await;
                    return;
                }
            };
            let _ = output
                .send(TransferMessage::QrSessionStarted {
                    urls: handle.urls().to_vec(),
                })
                .await;
            let mut events = handle.events();
            loop {
                tokio::select! {
                _ = cancel.cancelled() => {
                    handle.shutdown();
                    return;
                }
                event = events.recv() => match event {
                    Ok(event) => {
                        // 终态事件后服务自停，流随之结束（句柄 drop 兜底关停）。
                        let done = matches!(event, QrEvent::Finished | QrEvent::TimedOut);
                        let _ = output.send(TransferMessage::QrEvent(event)).await;
                        if done {
                            return;
                        }
                    }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => return,
                    }
                }
            }
        })
        .map(Message::Transfer),
    )
}

/// 服务启动失败的用户可见文案（保留底层错误）。
fn transfer_service_start_failed(error: &LocalSendError) -> String {
    tr!("Could not start transfer service: %1", error)
}

mod background;
mod device_checks;
mod device_search;
mod direct_send;
mod failures;
mod favorites;
mod history;
mod incoming;
mod incoming_question;
mod link_receive;
mod local_send_window;
mod messages;
mod notices;
mod qr_links;
mod receive_tasks;
mod receiver_role;
mod settings;
mod tasks;
mod verification;

pub(crate) use background::BackgroundWait;
pub(crate) use device_checks::{CheckedDevices, DeviceListOwner};
use device_search::DeviceSearch;
pub(crate) use direct_send::{
    DirectSendFailure, DirectSendOutcome, DirectSendPhase, DirectSendState, Outgoing,
};
pub(crate) use failures::failed_file_lines;
pub(crate) use favorites::{
    device_icon, service_favorites, AddressFormMessage, FavoriteAddressForm, FavoriteRow,
};
pub(crate) use history::{Direction, HistoryItem, HistoryRecord, HistoryResult, TransferHistory};
pub(crate) use incoming::{IncomingEntry, IncomingStep, IncomingTransferConfirmation};
pub(crate) use incoming_question::{IncomingQuestion, OfferedFiles, ReceivedText};
pub(crate) use link_receive::{LinkReceiveMessage, LinkReceivePhase, LinkReceiving};
pub(crate) use local_send_window::LocalSendPage;
pub(crate) use local_send_window::{ChooserTarget, LocalSendWindow, StagedSize, StagedTab};
pub(crate) use messages::{message_link, IncomingMessage, MessageTitle};
pub(crate) use notices::{NoticeSubject, NotificationOnScreen};
pub(crate) use qr_links::QrLinks;
pub(crate) use receiver_role::{receiver_lock_subscription, ReceiverRole};
pub(crate) use tasks::{
    ReceivePhase, ReceiveSource, ReceiveTask, TransferKind, TransferTask, TransferTasks,
};
pub(crate) use verification::{
    verification_lines, SenderTrust, VerificationLook, VerifiedTransferDevice,
};

pub(crate) use settings::receiver_failure_message;

#[cfg(test)]
pub(crate) mod tests;
