//! Bennu 文件管理器的 xdg-desktop-portal FileChooser 后端：主程序带服务参数起的另一个进程跑它。
//! 进程由 D-Bus activation 拉起后常驻；每个 FileChooser
//! 请求弹一个独立的选择窗口，窗口全部关闭后继续驻留，换取后续唤出的热启动速度。

mod conversion_task;
mod dbus_file_chooser;
mod filter;
mod keyboard_route;
mod location;
mod message;
mod phone_receive_task;
mod picker_request;
mod picker_session;
mod picker_windows;
mod preview_host;
mod session_dispatch;
mod sidebar_bridge;
mod sidebar_settings;
mod subscriptions;
mod task;
mod tasks;
mod theme;
mod thumbnail_dispatch;
mod tondo_shell;
mod window_frames;
mod window_size;

pub(crate) use message::Message;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use bennu_ui_types::{keyboard, window};

use crate::task::Task;

use dbus_file_chooser::{BridgeEvent, FileChooserInterface};
use picker_session::{PickerSession, SessionMessage};
use picker_windows::{close_picker_window, open_picker_window};
use session_dispatch::{apply_session_message, handle_address_input_focus_checked};
use tokio::sync::mpsc;

const PORTAL_BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.bennu";
const PORTAL_OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";

/// D-Bus → UI 的通道；进程引导早期创建，subscription 首次 poll 时取走。
static BRIDGE_SLOT: OnceLock<Mutex<Option<mpsc::Receiver<BridgeEvent>>>> = OnceLock::new();

struct PickerDaemon {
    windows: HashMap<window::Id, PickerSession>,
    look: theme::PickerLook,
    /// 最近一次收到的系统深浅色；开窗、系统设置变化时据此重算 `look`。
    system_look: bennu_theme::SystemLook,
    /// 系统的图标主题，用到过才读过；现在用不用看 [`PickerDaemon::icon_theme_in_use`]。
    system_icon_theme: Option<std::sync::Arc<desktop_linux::IconTheme>>,
    /// 画过文件夹自己选的主题图标：文件图标没选「跟随系统」也要读着主题。
    icon_theme_wanted: bool,
    keyboard_modifiers: keyboard::Modifiers,
    /// 各窗口的最大化状态（顶栏窗口按钮与缩放边用）。
    frames: window_frames::WindowFrames,
    /// 全进程唯一的预览会话（多选择窗并发时新请求顶掉旧会话，
    /// design 决策 #3）；含预览窗焦点/请求窗簿记。
    preview: preview_host::PreviewHost,
    /// 正在转换的窗口：取消按钮、关窗时停掉它（见 conversion_task）。
    conversion_cancels: HashMap<window::Id, tokio_util::sync::CancellationToken>,
    /// 开着「从手机接收」的窗口：关掉、收完、关窗时停掉它（见 phone_receive_task）。
    phone_receives: HashMap<window::Id, tokio_util::sync::CancellationToken>,
    /// 各窗口正在读的位置（目录、搜索）：换位置、关窗时停掉上一次的。
    listing_cancels: HashMap<window::Id, tokio_util::sync::CancellationToken>,
    /// 调用方给的父窗口，等原生窗口拿到再挂。
    pending_parents: HashMap<window::Id, tondo::Parent>,
    /// ffmpeg 有哪些编码器：进程里第一次遇到带过滤规则的请求时探测一次。
    conversion_encoders: EncoderProbe,
}

/// ffmpeg 编码器的探测进度。
enum EncoderProbe {
    NotStarted,
    Probing,
    Ready(file_core::ConversionEncoderAvailability),
}

impl PickerDaemon {
    fn new() -> Self {
        // 系统设置订阅的第一项到达前按浅色；之后每次开窗和系统设置变化都重算。
        let system_look = bennu_theme::SystemLook::UNKNOWN;
        PickerDaemon {
            windows: HashMap::new(),
            look: theme::resolve_look(system_look),
            system_look,
            system_icon_theme: None,
            icon_theme_wanted: false,
            keyboard_modifiers: keyboard::Modifiers::default(),
            frames: window_frames::WindowFrames::default(),
            preview: preview_host::PreviewHost::new(theme::state_database_path()),
            conversion_cancels: HashMap::new(),
            phone_receives: HashMap::new(),
            listing_cancels: HashMap::new(),
            pending_parents: HashMap::new(),
            conversion_encoders: EncoderProbe::NotStarted,
        }
    }

    /// 文件图标跟着系统的主题。窗口都关了就不跟，进程闲着时不听、不留图标。
    fn uses_icon_theme(&self) -> bool {
        let follows = self.look.file_icon_style == bennu_theme::file_icons::FileIconStyle::System;
        !self.windows.is_empty() && (follows || self.icon_theme_wanted)
    }

    fn icon_theme_in_use(&self) -> Option<&std::sync::Arc<desktop_linux::IconTheme>> {
        self.system_icon_theme
            .as_ref()
            .filter(|_| self.uses_icon_theme())
    }
}

fn update(daemon: &mut PickerDaemon, message: Message) -> Task<Message> {
    let selected_before = preview_host::selected_behind_preview(daemon);
    let task = dispatch(daemon, message);
    let left_behind = preview_host::close_preview_left_behind(daemon, selected_before);
    Task::batch([task, left_behind])
}

fn dispatch(daemon: &mut PickerDaemon, message: Message) -> Task<Message> {
    match message {
        Message::SystemLookChanged(system_look) => {
            daemon.system_look = system_look;
            daemon.look = theme::resolve_look(system_look);
            Task::none()
        }
        Message::SystemIconThemeChanged(theme) => {
            daemon.system_icon_theme = Some(theme);
            Task::none()
        }
        Message::IconThemeWanted => {
            daemon.icon_theme_wanted = true;
            Task::none()
        }
        Message::Bridge(bridge_event) => {
            // 桥事件携带一次性 reply sender，本体不可 Clone，而 Message 要
            // Clone：用 Arc 包。
            // Arc 拆包：桥事件在消息队列里独占所有权，try_unwrap 必成。
            let bridge_event = match std::sync::Arc::try_unwrap(bridge_event) {
                Ok(event) => event,
                Err(_) => unreachable!("桥事件独占所有权"),
            };
            match bridge_event {
                BridgeEvent::Invocation(invocation) => open_picker_window(daemon, *invocation),
                BridgeEvent::Withdrawn { request_path } => {
                    let asked = (daemon.windows.iter())
                        .find(|(_, session)| session.request_path() == request_path);
                    // 收回的同时用户刚好选完，窗口已经关了。
                    let Some((window, _)) = asked else {
                        return Task::none();
                    };
                    let window = *window;
                    crate::picker_windows::close_window(daemon, window)
                }
            }
        }
        Message::Session(window_id, session_message) => {
            apply_session_message(daemon, window_id, session_message)
        }
        Message::ConversionEncodersProbed(encoders) => {
            let ready = daemon
                .windows
                .keys()
                .map(|window| {
                    Task::done(Message::Session(
                        *window,
                        SessionMessage::ConversionEncodersReady(encoders.clone()),
                    ))
                })
                .collect::<Vec<_>>();
            daemon.conversion_encoders = EncoderProbe::Ready(encoders);
            Task::batch(ready)
        }
        Message::WindowCloseRequested(window_id) => {
            crate::picker_windows::close_window(daemon, window_id)
        }
        Message::WindowClosed(window_id) => {
            // 先关会话（要记下窗口大小），再忘掉窗口框的簿记。
            close_picker_window(daemon, window_id);
            daemon.frames.forget(window_id);
            // 预览窗被外部关闭或请求窗先亡：预览会话一并收尾。
            daemon.preview.handle_window_closed(window_id)
        }
        Message::KeyPressed {
            window,
            key,
            modifiers,
        } => keyboard_route::handle_key(daemon, window, key, modifiers),
        Message::AddressInputFocusChecked { window, is_focused } => {
            handle_address_input_focus_checked(daemon, window, is_focused)
        }
        Message::ModifiersChanged(modifiers) => {
            daemon.keyboard_modifiers = modifiers;
            Task::none()
        }
        Message::PreviewSpacePressed { source } => {
            preview_host::handle_space_pressed(daemon, source)
        }
        Message::Preview(preview_message) => {
            preview_host::handle_preview_message(daemon, preview_message)
        }
        Message::PreviewCloseFocused => daemon.preview.close_focused_preview(),
        Message::WindowResized {
            window,
            width,
            height,
        } => match daemon.windows.get(&window) {
            // 大图列数取自 List 视口宽缓存；多栏栏宽取自 ColumnsRail：
            // 栏容器的 on_scroll 不为 resize 发、列表的位置报告晚一帧，必须探针
            // 回写，否则拉宽窗口列数/栏宽要等下次滚动才更新。
            Some(_) => {
                daemon
                    .frames
                    .observe_size(window, bennu_ui_types::Size::new(width, height));
                Task::none()
            }
            None => preview_host::handle_window_resized(daemon, window, width, height),
        },
        Message::WindowFocused(window) => {
            // 预览窗 Esc 分层/失焦关闭（步骤 3）读这份焦点簿记。
            daemon.preview.focused_window = Some(window);
            daemon.preview.engine.note_window_focused(window);
            Task::none()
        }
        Message::WindowUnfocused(window) => {
            // 只清匹配来源的焦点：迟到的离开事件不得清掉新窗口焦点。
            if daemon.preview.focused_window == Some(window) {
                daemon.preview.focused_window = None;
            }
            // 预览窗失焦且未钉住 → 自动关闭（主软件 handle_window_
            // unfocused 同语义；关闭内部带焦点回请求窗）。
            daemon.preview.handle_window_unfocused(window)
        }
    }
}

async fn build_portal_connection(
    bridge_sender: mpsc::Sender<BridgeEvent>,
) -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::session()?
        .name(PORTAL_BUS_NAME)?
        .serve_at(PORTAL_OBJECT_PATH, FileChooserInterface::new(bridge_sender))?
        .build()
        .await
}

/// 跑文件选择服务，界面出错才返回。渲染用的环境变量、状态库的连接由调用方先备好：主题、侧边栏、预览偏好都读主程序的
/// 状态库。`gpu_works`：启动时在显卡上真画出过一帧。
pub fn run(gpu_works: bool) -> Result<(), tondo_linux::RunError> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let (bridge_sender, bridge_receiver) = mpsc::channel(16);
    BRIDGE_SLOT
        .set(Mutex::new(Some(bridge_receiver)))
        .expect("引导只跑一次，桥只放这一回");

    // zbus 与其 tokio runtime 驻留独立线程：main 线程由窗口的事件循环
    // 占着。
    std::thread::Builder::new()
        .name("portal-dbus".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Runtime::new() {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::error!("tokio runtime 创建失败: {error}");
                    std::process::exit(1);
                }
            };
            runtime.block_on(async move {
                let connection = match build_portal_connection(bridge_sender).await {
                    Ok(connection) => connection,
                    Err(error) => {
                        tracing::error!("D-Bus 服务启动失败: {error}");
                        std::process::exit(1);
                    }
                };
                // 连接对象与本线程同寿：pending 永不完成，保持 bus 名与
                // 对象注册直到进程退出。
                let _connection_guard = connection;
                futures::future::pending::<()>().await;
            });
        })
        .expect("D-Bus 线程创建失败");

    let fonts = theme::read_stored_fonts(&theme::state_database_path());
    tondo::fonts::choose_families(&fonts.interface_font, &fonts.monospace_font);
    bennu_preview::svg_fonts::share_interface_fonts();
    tondo_shell::run(fonts.interface_scale(), gpu_works)
}

#[cfg(test)]
pub(crate) fn test_daemon() -> PickerDaemon {
    PickerDaemon {
        windows: HashMap::new(),
        look: theme::PickerLook {
            theme: bennu_theme::ApplicationTheme::new(bennu_theme::SystemLook::UNKNOWN).active(
                bennu_theme::ThemeMode::Light,
                bennu_theme::ColorSchemePreset::Default,
                bennu_theme::AccentColor::Scheme,
            ),
            color_scheme: bennu_theme::ColorSchemePreset::Default,
            accent_color: bennu_theme::AccentColor::default(),
            sidebar_style: bennu_theme::window_controls::SidebarStyle::Embedded,
            window_transparency: bennu_theme::window_controls::WindowTransparency::default(),
            corner_roundness: bennu_theme::window_controls::CornerRoundness::default(),
            gpu_use: bennu_tondo::GpuUse::default(),
            window_controls: bennu_theme::window_controls::WindowControlsConfig::default(),
            file_icon_style: bennu_theme::file_icons::FileIconStyle::default(),
            clickable_pointer: tondo_ui::PointerShape::Default,
            animations: true,
        },
        system_look: bennu_theme::SystemLook::UNKNOWN,
        system_icon_theme: None,
        icon_theme_wanted: false,
        keyboard_modifiers: keyboard::Modifiers::default(),
        frames: window_frames::WindowFrames::default(),
        preview: preview_host::PreviewHost::new(std::path::PathBuf::new()),
        conversion_cancels: HashMap::new(),
        phone_receives: HashMap::new(),
        listing_cancels: HashMap::new(),
        pending_parents: HashMap::new(),
        conversion_encoders: EncoderProbe::NotStarted,
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
