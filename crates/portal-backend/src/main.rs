//! bennu-portal：Bennu 文件管理器的 xdg-desktop-portal FileChooser 后端。
//! 进程由 D-Bus activation 拉起后常驻（对齐 xdg-desktop-portal-gtk 的
//! 生命周期模型）；每个 FileChooser 请求弹一个独立的选择窗口，窗口全部
//! 关闭后继续驻留，换取后续唤出的热启动速度。

mod address_focus_probe;
mod dbus_file_chooser;
mod filter;
mod keyboard_route;
mod location;
mod message;
mod picker_request;
mod picker_session;
mod preview_host;
mod preview_scroll;
mod renderer_env;
mod sidebar_bridge;
mod sidebar_settings;
mod subscriptions;
mod tasks;
mod theme;
mod thumbnail_dispatch;
mod view;
mod window_frames;

pub(crate) use message::Message;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::picker_session::PickerLocation;
use bennu_preview::engine::PointerInterest;
use bennu_theme::control_pointer::{control_pointer, LinkPointer};
use bennu_theme::pointer_tracker::{track_pointer, PointerFollow, PointerPosition};
use iced::{keyboard, window, Element, Task};

use dbus_file_chooser::{BridgeEvent, FileChooserInterface, PickerInvocation};
use picker_session::SessionScrollRegion;
use picker_session::{PickerSession, PickerViewMode, SessionEffect, SessionMessage};
use tasks::{
    breadcrumb_scroll_to_end_task, columns_rail_scroll_to_end_task, load_path_suggestions_task,
    route_session_tasks, scan_location_task, scrollbar_layout_probe_task,
    stabilize_address_input_task,
};
use thumbnail_dispatch::spawn_thumbnail_tasks;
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
        }
    }
}

fn boot() -> (PickerDaemon, Task<Message>) {
    (PickerDaemon::new(), Task::none())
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
        Message::WindowClosed(window_id) => {
            daemon.frames.forget(window_id);
            close_picker_window(daemon, window_id);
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
        Message::WindowDragRequested { window } => window::drag(window),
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
            Some(session) => scrollbar_layout_probe_task(window, session),
            None => preview_host::handle_window_resized(daemon, window, width, height),
        },
        Message::WindowFocused(window) => {
            // 预览窗 Esc 分层/失焦关闭（步骤 3）读这份焦点簿记。
            daemon.preview.focused_window = Some(window);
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
                frame_tasks.extend(route_session_tasks(*window_id, session.advance_frame()));
            }
            frame_tasks.push(daemon.preview.advance_frame());
            Task::batch(frame_tasks)
        }
    }
}

fn open_picker_window(daemon: &mut PickerDaemon, invocation: PickerInvocation) -> Task<Message> {
    // WHY：进程常驻后主题不能锁死在登录时刻——用户在主程序换配色后，
    // 旧主题会跟随整个会话。每次开窗重读存储偏好（本地毫秒级 IO）。
    daemon.look = theme::resolve_look(daemon.system_mode);
    let PickerInvocation {
        request_path,
        spec,
        reply,
    } = invocation;
    // 记忆一次读入（目录 + 视图模式）：旧版文件无 view_mode 字段时
    // serde default 缺省，会话侧回落列表视图。
    let memory = location::load_portal_memory();
    let start = location::resolve_start_directory(
        spec.start_folder.as_deref(),
        memory.remembered_directory(),
    );
    let view_mode = PickerViewMode::from_storage_value(memory.stored_view_mode());
    let mut session = PickerSession::new(&spec, request_path, start.clone(), view_mode, reply);
    let effects = session.begin();

    let settings = window::Settings {
        size: view::window_size(),
        min_size: Some(view::window_min_size()),
        resizable: true,
        // 选择窗自己画顶栏（与主程序同一套嵌入式外壳）。
        decorations: false,
        ..window::Settings::default()
    };
    // 独立 app-id 供 niri window-rule 悬浮匹配（docs/niri.md），与 app-ui
    // 的 bennu-* 窗口家族保持同一命名约定。
    let mut settings = settings;
    settings.platform_specific.application_id = "bennu-filechooser".to_owned();
    let (window_id, open_task) = window::open(settings);
    daemon.windows.insert(window_id, session);

    // begin() 声明开窗所需效果（侧栏数据加载 + 初始导航），此处统一
    // 翻译，与 apply_session_message 同一翻译责任；开窗路径不经会话
    // update。扫描只翻任务本身——窗口 UI 尚未构建，面包屑滚尾挂了也
    // 无效，初始深层目录的揭示由 ScanReady 回填时的滚尾钩子完成。
    let mut startup_tasks = vec![open_task.discard()];
    for effect in effects {
        match effect {
            SessionEffect::NavigateLocation(location) => {
                startup_tasks.push(scan_location_task(window_id, location));
            }
            SessionEffect::ScanDirectory(directory) => {
                startup_tasks.push(scan_location_task(
                    window_id,
                    PickerLocation::Directory(directory),
                ));
            }
            SessionEffect::LoadSidebarData => {
                startup_tasks.push(sidebar_bridge::sidebar_data_task(window_id));
            }
            _ => {}
        }
    }
    startup_tasks.push(window::gain_focus(window_id));
    Task::batch(startup_tasks)
}

fn apply_session_message(
    daemon: &mut PickerDaemon,
    window_id: window::Id,
    session_message: SessionMessage,
) -> Task<Message> {
    // 侧栏拖宽按下：在取会话借用前拦截（需读 daemon 的指针簿记定
    // 起点，iced::Point 不进会话层），不进会话 update。
    if matches!(session_message, SessionMessage::SidebarResizeStarted)
        && daemon.windows.contains_key(&window_id)
    {
        sidebar_bridge::start_sidebar_resize(daemon, window_id);
        return Task::none();
    }
    let Some(session) = daemon.windows.get_mut(&window_id) else {
        return Task::none();
    };
    // 预览首帧/档位升级回流：缩略图回信先抄送预览宿主（引擎按等待
    // 标记与当前展示判定收货，迟到小图不回退），与会话行内显示互不
    // 影响（主软件 accept_preview_thumbnail_ready 的 Purpose::Preview
    // 分支对齐；预览属全进程，不按未窗过濾）。
    let preview_thumbnail_task = match &session_message {
        SessionMessage::ThumbnailReady { request, outcome } => daemon
            .preview
            .accept_session_thumbnail_outcome(request, outcome),
        _ => Task::none(),
    };
    // 滚动/滚动条消息由会话滚动子模块处理并批量产出 Task（视口回传
    // 内嵌的会话事件也在子模块内递归路由），不经会话效果路径。
    if session_message.is_scroll_message() {
        let tasks = session.handle_scroll_message(session_message);
        // 滚动路径不经 SessionEffect：缩略图请求同样在这里 drain 发起
        //（滚动正是视口更新 → 新行进入可见区间的触发源）。
        let thumbnail_tasks = spawn_thumbnail_tasks(window_id, session);
        return Task::batch(route_session_tasks(window_id, tasks).chain(thumbnail_tasks));
    }
    // 修饰键语义由这里合成：视图只报裸点击。
    let session_message = match session_message {
        SessionMessage::EntryClicked {
            index,
            ctrl: _,
            shift: _,
        } => SessionMessage::EntryClicked {
            index,
            ctrl: daemon.keyboard_modifiers.control(),
            shift: daemon.keyboard_modifiers.shift(),
        },
        SessionMessage::ColumnEntryClicked {
            lane,
            index,
            ctrl: _,
            shift: _,
        } => SessionMessage::ColumnEntryClicked {
            lane,
            index,
            ctrl: daemon.keyboard_modifiers.control(),
            shift: daemon.keyboard_modifiers.shift(),
        },
        other => other,
    };
    // 根目录扫描回填（初始打开或导航完成）：面包屑已按新目录布局，
    // 此时滚尾才有效——初始深层目录的揭示只能靠这个钩子（窗口构建
    // 时刻 UI 还不存在，open_picker_window 里挂 scroll_to 无效）。
    let is_root_scan_ready = matches!(
        &session_message,
        SessionMessage::ScanReady(result) if result.location == *session.location()
    );
    // 会话消息的判别式须在 update 消费前留存；聚焦与否按 update 之后的
    // 会话状态裁决（点面包屑当前段进编辑的判定在会话内完成，pre-state
    // 还没有会话，提前算会漏聚焦）。
    let may_begin_address_editing = matches!(
        session_message,
        SessionMessage::AddressEditingStarted | SessionMessage::BreadcrumbActivated { .. }
    );
    // 键盘补全把建议写入草稿后，光标必须落到草稿末尾（主软件
    // move_cursor_to_end 同步）；仅凭 text_input 刷新不会移动光标。
    let wants_address_cursor_end =
        matches!(session_message, SessionMessage::CompleteSuggestion { .. });
    let effect = session.update(session_message);
    // 会话消息统一收口处的缩略图泵：ThumbnailReady 回信处理完也走到这
    // 里再 drain，腾出的并发额度自然补位，无需定时器。
    let thumbnail_tasks = spawn_thumbnail_tasks(window_id, session);
    // 进入编辑的两条路径都要聚焦 + 全选：点击地址栏空白（恒真）、
    // 点击面包屑当前段（post-state 有会话才真）。
    let wants_address_focus = may_begin_address_editing && session.address_editing().is_some();
    let focus_task = if wants_address_focus {
        let input_id = view::address_input_id(session.request_path());
        Task::batch([
            iced::widget::operation::focus(input_id.clone()),
            iced::widget::operation::select_all(input_id),
        ])
    } else {
        Task::none()
    };
    let cursor_task = if wants_address_cursor_end {
        iced::widget::operation::move_cursor_to_end(view::address_input_id(session.request_path()))
    } else {
        Task::none()
    };
    // 根目录扫描回填的滚尾。
    let breadcrumb_reveal_task = if is_root_scan_ready {
        breadcrumb_scroll_to_end_task(session)
    } else {
        Task::none()
    };
    let task = match effect {
        // 导航类扫描：除扫描与布局探针外，面包屑滚到最右以揭示当前
        // 目录段。scroll_to 可穿透惯性滚动的包装（operate 逐字转发内层），
        // Id 已按请求路径命名空间不会串窗。
        SessionEffect::NavigateLocation(location) => Task::batch([
            scan_location_task(window_id, location),
            breadcrumb_scroll_to_end_task(session),
            scrollbar_layout_probe_task(window_id, session),
        ]),
        // 展开行扫描：只扫描 + 核实滚动条溢出，不滚面包屑（展开与
        // 当前目录段无关，强滚会打断用户正在看的面包屑位置）。
        SessionEffect::ScanDirectory(directory) => Task::batch([
            scan_location_task(window_id, PickerLocation::Directory(directory)),
            scrollbar_layout_probe_task(window_id, session),
        ]),
        // 多栏打开新栏需要扫描：扫描 + 横向滚到最右 + 探针（新栏视
        // 口缓存驱动键盘揭示与缩略图）。
        SessionEffect::ColumnScanAndReveal(directory) => Task::batch([
            scan_location_task(window_id, PickerLocation::Directory(directory)),
            columns_rail_scroll_to_end_task(session),
            scrollbar_layout_probe_task(window_id, session),
        ]),
        // 多栏栏链延伸但无需扫描（内容已有缓存）：只横向滚到最右。
        SessionEffect::ScrollColumnsRailToEnd => Task::batch([
            columns_rail_scroll_to_end_task(session),
            scrollbar_layout_probe_task(window_id, session),
        ]),
        // 多栏键盘揭示：该栏 scroll_to + 布局探针（同步视口缓存）。
        SessionEffect::ScrollColumnLaneTo { lane, offset_y } => Task::batch([
            iced::widget::operation::scroll_to(
                picker_session::scrollbar::scroll_id(
                    session.request_path(),
                    SessionScrollRegion::ColumnsLane(lane),
                ),
                iced::widget::scrollable::AbsoluteOffset {
                    x: 0.0,
                    y: offset_y,
                },
            ),
            Task::batch(route_session_tasks(
                window_id,
                [session.scrollbar_layout_probe_task(SessionScrollRegion::ColumnsLane(lane))],
            )),
        ]),
        SessionEffect::StabilizeAddressInput { request } => {
            stabilize_address_input_task(window_id, request)
        }
        SessionEffect::LoadPathSuggestions { request } => {
            load_path_suggestions_task(window_id, request)
        }
        SessionEffect::VerifyScrollbarLayout => scrollbar_layout_probe_task(window_id, session),
        // 侧栏数据一次性加载（打开时读一次）。
        SessionEffect::LoadSidebarData => sidebar_bridge::sidebar_data_task(window_id),
        // 未挂载设备：挂载回信携带目标路径/错误。
        SessionEffect::DeviceAction(id, action) => {
            sidebar_bridge::device_action_task(window_id, id, action)
        }
        SessionEffect::UnlockDevice(attempt) => {
            sidebar_bridge::unlock_device_task(window_id, attempt)
        }
        // 网络连接：先查主程序已存凭证（密钥环），查不到按无 app 凭证
        // 挂载——选择器没有凭据表单，失败只在侧栏提示（app-ui 手动连接
        // 的 lookup 流程裁剪版）。
        SessionEffect::MountConnection(id) => {
            sidebar_bridge::mount_connection_task(window_id, session, id)
        }
        // 键盘导航滚动跟随：scroll_to 可穿透惯性滚动的包装直达内层
        // scrollable（Id 按请求路径命名空间不会串窗）；只对 List 发布局
        // 探针，回信纠偏视口缓存。
        SessionEffect::ScrollListTo { offset_y } => Task::batch([
            iced::widget::operation::scroll_to(
                picker_session::scrollbar::scroll_id(
                    session.request_path(),
                    SessionScrollRegion::List,
                ),
                iced::widget::scrollable::AbsoluteOffset {
                    x: 0.0,
                    y: offset_y,
                },
            ),
            Task::batch(route_session_tasks(
                window_id,
                [session.scrollbar_layout_probe_task(SessionScrollRegion::List)],
            )),
        ]),
        SessionEffect::Confirmed(paths) => {
            tracing::info!("选择完成：{} 个条目", paths.len());
            window::close(window_id)
        }
        SessionEffect::Dismissed => window::close(window_id),
        SessionEffect::None => Task::none(),
    };
    Task::batch([
        task,
        focus_task,
        cursor_task,
        breadcrumb_reveal_task,
        Task::batch(thumbnail_tasks),
        preview_thumbnail_task,
    ])
}

fn remember_portal_memory(session: &PickerSession) {
    // last_directory 与 view_mode 同一写入函数整体落盘，避免两个写者
    // 互相覆盖字段。回收站不是目录：不作为下次开窗的起始目录（真实路径
    // 记忆才有导航价值），保留旧记忆的目录，只更新视图模式。
    let last_directory = match session.target_directory() {
        Some(directory) => Some(directory.to_path_buf()),
        None => location::load_portal_memory().last_directory,
    };
    let memory = location::PortalMemory {
        last_directory,
        view_mode: Some(session.chosen_view_mode().storage_value().to_owned()),
    };
    location::store_portal_memory(&memory);
}

fn close_picker_window(daemon: &mut PickerDaemon, window_id: window::Id) {
    if let Some(session) = daemon.windows.remove(&window_id) {
        // 所有关窗路径（确认/取消/窗口管理器关闭）都汇到这里：记忆在
        // 此单点写回，点 X 关窗也记住视图模式。
        remember_portal_memory(&session);
        session.window_closed();
    }
}

/// 左键按下后探查地址输入框焦点：仅窗口处于编辑态时发起（主软件
/// handle_window_pointer_pressed 里 AddressInputFocusChecked 的机制照搬
/// ——text_input 在点击落到自身 bounds 之外时会自行失焦，控件消息先于
/// 本 subscription 消息入队，探查时焦点已就位，结果可信）。
fn check_address_input_focus(daemon: &PickerDaemon, window_id: window::Id) -> Task<Message> {
    let Some(session) = daemon.windows.get(&window_id) else {
        return Task::none();
    };
    if session.address_editing().is_none() {
        return Task::none();
    }
    iced::advanced::widget::operate(address_focus_probe::AddressInputFocusCheck::new(
        window_id,
        view::address_input_id(session.request_path()),
    ))
}

/// 探查回信：失焦且编辑会话仍在（未被同批的提交/取消消费，如点击
/// 建议行先提交导航）才取消编辑——与主软件 AddressInputFocusChecked
/// 处理里的 checked_session_is_current 复核同构。
fn handle_address_input_focus_checked(
    daemon: &mut PickerDaemon,
    window_id: window::Id,
    is_focused: bool,
) -> Task<Message> {
    if is_focused {
        return Task::none();
    }
    let session_still_editing = daemon
        .windows
        .get(&window_id)
        .is_some_and(|session| session.address_editing().is_some());
    if session_still_editing {
        apply_session_message(daemon, window_id, SessionMessage::AddressEditingCancelled)
    } else {
        Task::none()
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
        return "预览".to_owned();
    }
    daemon
        .windows
        .get(&window_id)
        .map(view::session_window_title)
        .unwrap_or_else(|| "Bennu 文件选择".to_string())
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
    let _ = BRIDGE_SLOT.set(Mutex::new(Some(bridge_receiver)));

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
    let result = iced::daemon(boot, update, view_picker)
        .title(daemon_title)
        .settings(iced::Settings {
            default_text_size: bennu_theme::typography::BODY_SIZE.into(),
            ..iced::Settings::default()
        })
        .subscription(subscriptions::subscription)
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
            sidebar_style: bennu_theme::window_controls::SidebarStyle::Embedded,
            window_controls: bennu_theme::window_controls::WindowControlsConfig::default(),
            control_pointer: bennu_theme::control_pointer::ControlPointer::default(),
        },
        system_mode: bennu_theme::AppearanceMode::Light,
        keyboard_modifiers: keyboard::Modifiers::default(),
        cursor_position: PointerPosition::default(),
        pointer_held_window: None,
        sidebar_resize: HashMap::new(),
        frames: window_frames::WindowFrames::default(),
        preview: preview_host::PreviewHost::new(std::path::PathBuf::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picker_request::{PickerKind, PickerRequestSpec};

    /// 指针移动只在跟着指针走时才作为消息：选择窗按住左键期间每次都要，松开后只记录；
    /// 没有底部控制条的预览窗只记录。
    #[test]
    fn pointer_moves_become_messages_only_while_something_follows_them() {
        let follows_every_move = |daemon: &PickerDaemon, window| {
            matches!(pointer_follow(daemon, window), PointerFollow::Moves(_))
        };
        let mut daemon = test_daemon();
        let picker = window::Id::unique();
        assert!(matches!(
            pointer_follow(&daemon, picker),
            PointerFollow::Still
        ));
        drop(update(
            &mut daemon,
            Message::WindowLeftPressed { window: picker },
        ));
        assert!(follows_every_move(&daemon, picker));
        drop(update(
            &mut daemon,
            Message::PreviewPointerReleased { window: picker },
        ));
        assert!(!follows_every_move(&daemon, picker));

        let preview = window::Id::unique();
        daemon.preview.engine.preview_window = Some(preview);
        assert!(matches!(
            pointer_follow(&daemon, preview),
            PointerFollow::Still
        ));
    }
    use crate::subscriptions::active_media_streams;
    use crate::view::session_window_title;

    fn session_with_title(title: Option<&str>) -> PickerSession {
        let (reply, _receiver) = tokio::sync::oneshot::channel();
        let base = tempfile::tempdir().unwrap();
        PickerSession::new(
            &PickerRequestSpec {
                kind: PickerKind::SaveFile { default_name: None },
                accept_label: None,
                title: title.map(str::to_string),
                filters: Vec::new(),
                active_filter: None,
                start_folder: None,
                choices: Vec::new(),
            },
            "/req/test".to_string(),
            base.keep(),
            PickerViewMode::List,
            reply,
        )
    }

    #[test]
    fn window_title_prefers_caller_title() {
        let session = session_with_title(Some("导出报告"));
        assert_eq!(session_window_title(&session), "导出报告");
    }

    #[test]
    fn window_title_falls_back_to_kind_default() {
        let session = session_with_title(None);
        assert_eq!(session_window_title(&session), "另存为");
    }

    #[test]
    fn media_streams_gated_by_engine_activity() {
        // 空闲引擎：四路媒体订阅全部不挂载。
        let daemon = test_daemon();
        let media = active_media_streams(&daemon.preview.engine);
        assert!(!media.audio_tick);
        assert!(!media.video_tick);
        assert!(media.animated_image.is_none());
        assert!(media.video.is_none());
    }

    #[test]
    fn media_streams_active_while_video_preview_is_playing() {
        // 视频播放中：进度 tick 与帧流两路同时挂载。走真实流程：内容到了 → 量好屏幕 → 开播。
        use bennu_preview::preview::{PreviewContent, PreviewState, VideoPreviewDetails};
        use bennu_preview::preview_message::PreviewMessage;
        use bennu_preview::video_preview::{
            VideoColor, VideoPrimaries, VideoProbe, VideoStreamFacts, VideoTransfer, YuvMatrix,
        };
        let mut daemon = test_daemon();
        let engine = &mut daemon.preview.engine;
        let path = std::path::PathBuf::from("/tmp/movie.mp4");
        engine.preview = Some(PreviewState::Loading(path.clone()));
        let probe = VideoProbe {
            video: Some(VideoStreamFacts {
                ordinal: 0,
                codec: "h264".to_owned(),
                width: 640,
                height: 360,
                sample_aspect: (1, 1),
                frame_rate: Some((30, 1)),
                rotation: 0,
                pixel_format: None,
                color: VideoColor {
                    matrix: YuvMatrix::Bt709,
                    transfer: VideoTransfer::Sdr,
                    primaries: VideoPrimaries::Bt709,
                },
                interlaced: false,
                bit_rate: None,
            }),
            ..VideoProbe::default()
        };
        let content = PreviewContent::Video {
            path: path.clone(),
            details: std::sync::Arc::new(VideoPreviewDetails {
                len: 1,
                probe,
                subtitles: Vec::new(),
            }),
            frame: None,
        };
        drop(engine.accept_preview(path.clone(), Ok(content), 1));
        drop(engine.handle(PreviewMessage::VideoPreviewDisplayMeasured(
            path.clone(),
            Some(iced::Size::new(1920, 1080)),
        )));

        let media = active_media_streams(&daemon.preview.engine);
        assert!(!media.audio_tick);
        assert!(media.video_tick);
        assert!(media.video.is_some_and(|segment| segment.path == path));
        assert!(media.animated_image.is_none());
    }
}
