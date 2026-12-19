//! bennu-portal：Bennu 文件管理器的 xdg-desktop-portal FileChooser 后端。
//! 进程由 D-Bus activation 拉起后常驻（对齐 xdg-desktop-portal-gtk 的
//! 生命周期模型）；每个 FileChooser 请求弹一个独立的选择窗口，窗口全部
//! 关闭后继续驻留，换取后续唤出的热启动速度。

mod conversion_task;
mod dbus_file_chooser;
mod filter;
mod iced_requests;
mod iced_scroll;
mod keyboard_route;
mod location;
mod message;
mod native_window;
mod phone_receive_task;
mod picker_request;
mod picker_session;
mod picker_windows;
mod preview_host;
mod preview_scroll;
mod renderer_env;
mod session_dispatch;
mod sidebar_bridge;
mod sidebar_settings;
mod subscriptions;
mod system_clipboard;
mod task;
mod tasks;
mod theme;
mod thumbnail_dispatch;
mod tondo_shell;
mod view;
mod window_frames;

pub(crate) use message::Message;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use bennu_preview::engine::PointerInterest;
use bennu_theme::control_pointer::{control_pointer, LinkPointer};
use bennu_theme::pointer_tracker::{track_pointer, PointerFollow, PointerPosition};
use iced::{keyboard, window, Element};

use crate::task::{PortalTask, Task};

use dbus_file_chooser::{BridgeEvent, FileChooserInterface};
use picker_session::{PickerSession, SessionMessage};
use picker_windows::{close_picker_window, open_picker_window};
use session_dispatch::{
    apply_session_message, check_address_input_focus, handle_address_input_focus_checked,
};
use tasks::scrollbar_layout_probe_task;
use tokio::sync::mpsc;

const PORTAL_BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.bennu";
const PORTAL_OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";

/// D-Bus → UI 的通道；进程引导早期创建，subscription 首次 poll 时取走。
static BRIDGE_SLOT: OnceLock<Mutex<Option<mpsc::Receiver<BridgeEvent>>>> = OnceLock::new();

struct PickerDaemon {
    windows: HashMap<window::Id, PickerSession>,
    look: theme::PickerLook,
    /// 最近一次收到的系统深浅色；开窗、系统设置变化时据此重算 `look`。
    system_mode: bennu_theme::AppearanceMode,
    keyboard_modifiers: keyboard::Modifiers,
    /// 选择窗里指针最后的位置（拖宽增量基准；与主程序 FileBrowser.cursor_position
    /// 同一角色）。窗口根部的指针记录器静默写入，按下时读取。
    cursor_position: PointerPosition,
    /// 按住左键的窗口：按住期间这个窗口的指针移动才作为消息进来（拖宽侧栏、拖列宽、平移）。
    pointer_held_window: Option<window::Id>,
    /// 进行中的侧栏拖宽：窗口 → 起点（指针 X + 起始宽度）。
    sidebar_resize: HashMap<window::Id, sidebar_bridge::SidebarResizeDrag>,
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
    /// 各选择窗的原生窗口（拖放线程、挂在调用方窗口下面），见 native_window。
    natives: HashMap<window::Id, native_window::NativeWindowState>,
    /// 调用方给的父窗口，等原生窗口拿到再挂。
    pending_parents: HashMap<window::Id, desktop_linux::foreign_parent::ForeignParent>,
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
        let system_mode = bennu_theme::AppearanceMode::Light;
        PickerDaemon {
            windows: HashMap::new(),
            look: theme::resolve_look(system_mode),
            system_mode,
            keyboard_modifiers: keyboard::Modifiers::default(),
            cursor_position: PointerPosition::default(),
            pointer_held_window: None,
            sidebar_resize: HashMap::new(),
            frames: window_frames::WindowFrames::default(),
            preview: preview_host::PreviewHost::new(theme::state_database_path()),
            conversion_cancels: HashMap::new(),
            phone_receives: HashMap::new(),
            listing_cancels: HashMap::new(),
            natives: HashMap::new(),
            pending_parents: HashMap::new(),
            conversion_encoders: EncoderProbe::NotStarted,
        }
    }
}

fn boot() -> (PickerDaemon, iced::Task<Message>) {
    (PickerDaemon::new(), iced::Task::none())
}

/// iced 外壳：门户交回的活翻成 iced 的活再跑。
fn iced_update(daemon: &mut PickerDaemon, message: Message) -> iced::Task<Message> {
    update(daemon, message).into_iced()
}

fn update(daemon: &mut PickerDaemon, message: Message) -> Task<Message> {
    match message {
        Message::SystemModeChanged(system_mode) => {
            daemon.system_mode = system_mode;
            daemon.look = theme::resolve_look(system_mode);
            Task::none()
        }
        Message::Bridge(bridge_event) => {
            // 桥事件携带一次性 reply sender，本体不可 Clone；Message 的
            // Clone bound 是 iced 面板/控件的静态要求，桥事件从不进控件
            // 树，Arc 包裹即可满足。
            // Arc 拆包：桥事件在消息队列里独占所有权，try_unwrap 必成。
            let bridge_event = match std::sync::Arc::try_unwrap(bridge_event) {
                Ok(event) => event,
                Err(_) => unreachable!("桥事件独占所有权"),
            };
            let BridgeEvent::Invocation(invocation) = bridge_event;
            open_picker_window(daemon, invocation)
        }
        Message::Session(window_id, session_message) => {
            apply_session_message(daemon, window_id, session_message)
        }
        Message::NativeWindowLoaded { window, native } => {
            native_window::native_window_loaded(daemon, window, native)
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
        Message::WindowCloseRequested(window_id) => native_window::close_window(daemon, window_id),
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
            captured,
        } => keyboard_route::handle_key(daemon, window, key, modifiers, captured),
        Message::WindowLeftPressed { window } => {
            daemon.pointer_held_window = Some(window);
            check_address_input_focus(daemon, window)
        }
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
        Message::WindowControl { window, kind } => {
            window_frames::handle_window_control(daemon, window, kind)
        }
        Message::WindowDragRequested { window } => {
            crate::task::window(window, crate::task::WindowAction::Drag)
        }
        Message::WindowResizeEdgePressed { window, direction } => {
            window_frames::handle_resize_edge_pressed(daemon, window, direction)
        }
        Message::WindowMaximizeObserved { window, maximized } => {
            window_frames::accept_maximize_observed(daemon, window, maximized);
            Task::none()
        }
        Message::PreviewPointerMoved { window, position } => {
            sidebar_bridge::handle_pointer_moved(daemon, window, position)
        }
        Message::PreviewPointerLeft { window } => {
            // 拖宽中指针离窗：拖宽终止（增量无从继续，恢复代价只是重按）。
            daemon.sidebar_resize.remove(&window);
            daemon.preview.handle_pointer_left(window)
        }
        Message::PreviewPointerReleased { window } => {
            daemon.pointer_held_window = None;
            if daemon.preview.is_preview_window(window) {
                daemon.preview.finish_window_drags()
            } else {
                daemon.sidebar_resize.remove(&window);
                Task::none()
            }
        }
        Message::PreviewSqliteDragFinished => daemon.preview.finish_window_drags(),
        Message::PreviewCloseFocused => daemon.preview.close_focused_preview(),
        Message::WindowResized {
            window,
            width,
            height,
        } => match daemon.windows.get(&window) {
            // 大图列数取自 List 视口宽缓存；多栏栏宽取自 ColumnsRail：
            // 栏容器的 on_scroll 不为 resize 发、列表的位置报告晚一帧，必须探针
            // 回写，否则拉宽窗口列数/栏宽要等下次滚动才更新。
            Some(session) => {
                daemon
                    .frames
                    .observe_size(window, iced::Size::new(width, height));
                scrollbar_layout_probe_task(window, session)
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
        Message::AnimationTick => {
            // 帧时钟仅在动画活跃期间存在（见 subscription 的挂载条件），
            // 逐窗口推进动画并批量路由产出的 Task；预览窗（chrome 淡入
            // 淡出/预览树/惯性滚动）一并推进。
            let mut frame_tasks = Vec::new();
            for (window_id, session) in daemon.windows.iter_mut() {
                let requests = session.advance_frame();
                frame_tasks.push(crate::task::scroll(
                    *window_id,
                    session.request_path(),
                    requests,
                ));
            }
            frame_tasks.push(daemon.preview.advance_frame());
            Task::batch(frame_tasks)
        }
    }
}

fn view_picker(daemon: &PickerDaemon, window_id: window::Id) -> Element<'_, Message> {
    let (content, position) = if daemon.preview.is_preview_window(window_id) {
        // 预览窗视图适配层（面板 + 滚动接线 + chrome + 拖动面 + resize）。
        (
            view::preview_window_view(daemon, window_id),
            daemon.preview.preview_window_pointer.clone(),
        )
    } else if let Some(session) = daemon.windows.get(&window_id) {
        (
            view::picker_window_view(daemon, session, window_id),
            daemon.cursor_position.clone(),
        )
    } else {
        // 拾取窗之外的未知窗口安全空白。
        return iced::widget::text("").into();
    };
    let tracked = track_pointer(content, Some(position), pointer_follow(daemon, window_id));
    // 选择窗和预览窗里没有链接部件，不需要跨帧共用的链接信号。
    control_pointer(tracked, daemon.look.control_pointer, LinkPointer::default())
}

/// 这个窗口的指针移动怎样作为消息进来。每条消息都会重建所有窗口，所以只在跟着指针走时才要：
/// 按住左键的窗口要跟（拖宽侧栏、拖列宽、平移）；预览窗按引擎要的（底部控制条只要进出底部
/// 那一条，全屏时只在控件藏着时要）。其余时候位置和时刻只记在窗口根部的记录器里。
fn pointer_follow(daemon: &PickerDaemon, window: window::Id) -> PointerFollow<'static, Message> {
    let on_move = move |position| Message::PreviewPointerMoved { window, position };
    if daemon.pointer_held_window == Some(window) {
        return PointerFollow::Moves(Box::new(on_move));
    }
    if !daemon.preview.is_preview_window(window) {
        return PointerFollow::Still;
    }
    match daemon.preview.engine.preview_window_pointer_interest() {
        PointerInterest::Nothing => PointerFollow::Still,
        PointerInterest::Band { top, bottom } => PointerFollow::Band {
            top,
            bottom,
            on_move: Box::new(on_move),
        },
        PointerInterest::Moves => PointerFollow::Moves(Box::new(on_move)),
    }
}

fn daemon_title(daemon: &PickerDaemon, window_id: window::Id) -> String {
    if daemon.preview.is_preview_window(window_id) {
        return bennu_localization::tr!("Preview - Bennu");
    }
    daemon
        .windows
        .get(&window_id)
        .map(view::session_window_title)
        .unwrap_or_else(|| bennu_localization::tr!("File Chooser - Bennu"))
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

fn main() {
    renderer_env::apply_renderer_environment();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    // 主题、侧边栏、预览偏好都读主程序的状态库，整个进程共用这一份连接。
    // 打开失败不在这里处理：各读取方拿不到库时会各自记日志并回退默认值。
    let _state_database = bennu_state::StateDatabase::open(theme::state_database_path());

    let (bridge_sender, bridge_receiver) = mpsc::channel(16);
    BRIDGE_SLOT
        .set(Mutex::new(Some(bridge_receiver)))
        .expect("引导只跑一次，桥只放这一回");

    // zbus 与其 tokio runtime 驻留独立线程：iced 的 daemon 必须在
    // main 线程同步驱动（其内部自建 executor），二者互不嵌套。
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
                iced::futures::future::pending::<()>().await;
            });
        })
        .expect("D-Bus 线程创建失败");

    let fonts = theme::read_stored_fonts(&theme::state_database_path());
    bennu_theme::font_families::adopt_font_families(&fonts.interface_font, &fonts.monospace_font);
    bennu_preview::svg_fonts::share_interface_fonts();
    let interface_scale = fonts.interface_scale();
    // 选择窗口默认用 Tondo 画（见 `tondo_shell`）；iced 版删掉之前留着退路：`BENNU_ICED=1` 还用 iced。
    if std::env::var_os("BENNU_ICED").is_none_or(|value| value != "1") {
        if let Err(error) = tondo_shell::run(interface_scale) {
            tracing::error!("选择窗口运行失败: {error}");
            std::process::exit(1);
        }
        return;
    }
    system_clipboard::use_wayland_data_device();
    let result = iced::daemon(boot, iced_update, view_picker)
        .title(daemon_title)
        .settings(iced::Settings {
            default_text_size: bennu_theme::typography::BODY_SIZE.into(),
            ..iced::Settings::default()
        })
        .subscription(subscriptions::iced_subscription)
        .theme(|daemon: &PickerDaemon, _| daemon.look.theme.clone())
        .scale_factor(move |_, _| interface_scale)
        .run();
    if let Err(error) = result {
        tracing::error!("选择窗口运行失败: {error}");
        std::process::exit(1);
    }
}

/// 测试专用 daemon：绕过 new() 的主题解析（需 tokio reactor），
/// 预览库路径指向空（配置回落默认，隔离测试机配置）。
#[cfg(test)]
pub(crate) fn test_daemon() -> PickerDaemon {
    PickerDaemon {
        windows: HashMap::new(),
        look: theme::PickerLook {
            theme: iced::Theme::Light,
            color_scheme: bennu_theme::ColorSchemePreset::Default,
            sidebar_style: bennu_theme::window_controls::SidebarStyle::Embedded,
            window_controls: bennu_theme::window_controls::WindowControlsConfig::default(),
            control_pointer: bennu_theme::control_pointer::ControlPointer::default(),
            file_icon_style: bennu_theme::file_icons::FileIconStyle::default(),
        },
        system_mode: bennu_theme::AppearanceMode::Light,
        keyboard_modifiers: keyboard::Modifiers::default(),
        cursor_position: PointerPosition::default(),
        pointer_held_window: None,
        sidebar_resize: HashMap::new(),
        frames: window_frames::WindowFrames::default(),
        preview: preview_host::PreviewHost::new(std::path::PathBuf::new()),
        conversion_cancels: HashMap::new(),
        phone_receives: HashMap::new(),
        listing_cancels: HashMap::new(),
        natives: HashMap::new(),
        pending_parents: HashMap::new(),
        conversion_encoders: EncoderProbe::NotStarted,
    }
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
