//! 进程里唯一的 Wayland 数据设备线程：剪贴板、主选区、各窗口的拖放（见 [`handle`] 为什么只能有一个）。
//!
//! 线程借着窗口库的连接（`Backend::from_foreign_display`），平时阻塞在事件循环里，只在 Wayland 事件、
//! 命令、关闭和定时器上醒。它不做会被别人卡住的事：给接收方写、读对方给的内容都是管道可写、可读时
//! 做一段，所以等它（挂上、摘下窗口，退出）不会把调用方卡住。

#[cfg(test)]
mod connection_tests;
mod drag_icon;
mod drop_read;
mod file_drag;
mod handle;
mod handlers;
mod payload;
mod pipe_read;
mod selection;
mod source_session;
mod target_session;
#[cfg(test)]
mod tests;

use payload::DragPayload;

use crate::dropped_content::{DropAcceptance, DropReading, DroppedPayload};
use handle::{Command, WindowKey};
pub use handle::{WaylandDataDevice, WaylandDataDeviceError, WaylandWindowDnd};
pub(crate) use selection::TEXT_MIME_TYPES;
pub use selection::{SelectionContent, SelectionTarget};
pub use source_session::{
    WaylandDndCommandError, WaylandFileDragIcon, WaylandFileDragIconError,
    WaylandFileDragSessionId, WaylandFileDragSourceEvent,
};
pub use target_session::WaylandFileDropTargetSessionId;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use smithay_client_toolkit::data_device_manager::{
    data_device::DataDevice, data_source::DragSource, DataDeviceManagerState,
};
use smithay_client_toolkit::primary_selection::device::PrimarySelectionDevice;
use smithay_client_toolkit::primary_selection::PrimarySelectionManagerState;
use smithay_client_toolkit::reexports::calloop::channel::{self, Channel};
use smithay_client_toolkit::reexports::calloop::{EventLoop, LoopHandle};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::shm::{slot::SlotPool, Shm};
use thiserror::Error;
use tokio::sync::mpsc::UnboundedSender;
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
    wl_keyboard::WlKeyboard, wl_pointer::WlPointer, wl_seat::WlSeat, wl_surface,
};
use wayland_client::{Connection, Proxy, QueueHandle};

use self::drag_icon::{WaylandDragIconSurface, INITIAL_DRAG_ICON_POOL_BYTES};
use self::selection::{ClipboardSource, PrimarySource};
use crate::file_clipboard::{FileClipboardPayloadError, URI_LIST_MIME};

const FILE_DRAG_SOURCE_MIME_TYPES: &[&str] = &[
    INTERNAL_FILE_DRAG_MIME,
    URI_LIST_MIME,
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
];
const FILE_DRAG_SOURCE_ACTIONS: DndAction = DndAction::Copy.union(DndAction::Move);
const INTERNAL_FILE_DRAG_MIME: &str = "application/x-bennu-internal-dnd";
const DRAG_REQUEST_TTL: Duration = Duration::from_millis(750);

/// 窗口库的 `wl_display` 和一个窗口的 `wl_surface`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WaylandWindowHandle {
    pub display_ptr: usize,
    pub surface_ptr: usize,
}

impl WaylandWindowHandle {
    pub fn new(display_ptr: usize, surface_ptr: usize) -> Self {
        Self {
            display_ptr,
            surface_ptr,
        }
    }
}

#[derive(Debug, Clone)]
pub enum WaylandDndEvent {
    FilesDropped(WaylandDndFileDrop),
    FileDropFailed {
        target_session_id: WaylandFileDropTargetSessionId,
        details: String,
    },
    FileDragSource(WaylandFileDragSourceEvent),
    FileDropTarget(WaylandFileDropTargetEvent),
    RuntimeFailed(String),
}

#[derive(Debug, Clone)]
pub struct WaylandDndFileDrop {
    pub target_session_id: WaylandFileDropTargetSessionId,
    /// 文件（复制、移动），或拖进来的内容（图片、文字、网址：存成新文件）。
    pub payload: DroppedPayload,
    pub origin: WaylandDndDropOrigin,
    pub position: Option<WaylandDndDropPosition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaylandDndDropOrigin {
    External,
    Internal(WaylandFileDragSessionId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaylandDndDropPosition {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WaylandFileDropTargetEvent {
    Entered {
        target_session_id: WaylandFileDropTargetSessionId,
        origin: WaylandDndDropOrigin,
        position: WaylandDndDropPosition,
    },
    Moved {
        target_session_id: WaylandFileDropTargetSessionId,
        position: WaylandDndDropPosition,
    },
    Left {
        target_session_id: WaylandFileDropTargetSessionId,
    },
    Dropped {
        target_session_id: WaylandFileDropTargetSessionId,
        position: Option<WaylandDndDropPosition>,
    },
}

impl WaylandFileDropTargetEvent {
    pub fn target_session_id(self) -> WaylandFileDropTargetSessionId {
        match self {
            Self::Entered {
                target_session_id, ..
            }
            | Self::Moved {
                target_session_id, ..
            }
            | Self::Left { target_session_id }
            | Self::Dropped {
                target_session_id, ..
            } => target_session_id,
        }
    }
}

#[derive(Debug, Error)]
pub enum WaylandDndError {
    #[error("Wayland drag payload for {mime} is not UTF-8: {source}")]
    PayloadUtf8 {
        mime: String,
        #[source]
        source: std::str::Utf8Error,
    },
    #[error("Wayland drag payload for {mime} is invalid: {source}")]
    Payload {
        mime: String,
        #[source]
        source: FileClipboardPayloadError,
    },
    #[error("Wayland internal drop has no matching source session")]
    InternalDropSessionUnavailable,
}

struct DataDeviceWorker {
    registry_state: RegistryState,
    seat_state: SeatState,
    compositor: WlCompositor,
    shm_state: Shm,
    data_device_state: DataDeviceManagerState,
    /// 合成器没有主选区时是 `None`：主选区读不到、放不进，别的照常。
    primary_selection_state: Option<PrimarySelectionManagerState>,
    drag_icon_pool: SlotPool,
    connection: Connection,
    seat_objects: Vec<SeatObject>,
    /// 最近有输入的 seat：放剪贴板、读剪贴板都用它。
    input_seat: Option<WlSeat>,
    windows: Vec<AttachedWindow>,
    drag_sources: Vec<DragSession>,
    active_drop_target: Option<ActiveDropTarget>,
    clipboard: Option<ClipboardSource>,
    primary: Option<PrimarySource>,
    loop_handle: LoopHandle<'static, DataDeviceWorker>,
    pending_file_drag: Option<PendingFileDrag>,
    active_left_press: Option<PointerPress>,
}

/// 一个 seat 上的东西。数据设备、主选区设备跟着 seat 走：合成器可能已经给它们发了带新对象的事件，
/// 跟着键盘放掉会让连接断掉（见 iced 坑「剪贴板的 data device 跟着 seat 走」）。
struct SeatObject {
    seat: WlSeat,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    data_device: DataDevice,
    primary_device: Option<PrimarySelectionDevice>,
    latest_serial: Option<u32>,
}

impl SeatObject {
    fn release_pointer(&mut self) {
        if let Some(pointer) = self.pointer.take().filter(|pointer| pointer.version() >= 3) {
            pointer.release();
        }
    }

    fn release_keyboard(&mut self) {
        if let Some(keyboard) = self
            .keyboard
            .take()
            .filter(|keyboard| keyboard.version() >= 3)
        {
            keyboard.release();
        }
    }
}

/// seat 没了、线程退出时把指针、键盘和 seat 交还给服务端：连接是和窗口共用的，丢掉代理只在本进程这头
/// 销毁，服务端的对象还在、事件照发（指针每动一下都多发一份）。数据设备、主选区设备 sctk 在 drop 时
/// 自己交还。
impl Drop for SeatObject {
    fn drop(&mut self) {
        self.release_pointer();
        self.release_keyboard();
        if self.seat.version() >= 5 {
            self.seat.release();
        }
    }
}

/// 挂上来的窗口：它的面、收什么、事件发给谁。
struct AttachedWindow {
    key: WindowKey,
    surface: wl_surface::WlSurface,
    acceptance: DropAcceptance,
    events: UnboundedSender<WaylandDndEvent>,
}

struct DragSession {
    window: WindowKey,
    session_id: WaylandFileDragSessionId,
    source: DragSource,
    payload: DragPayload,
    _icon_surface: WaylandDragIconSurface,
}

#[derive(Clone)]
struct ActiveDropTarget {
    window: WindowKey,
    target_session_id: WaylandFileDropTargetSessionId,
    origin: WaylandDndDropOrigin,
    /// 先读的格式（悬停时接受的就是它）。
    mime_type: String,
    reading: DropReading,
    position: WaylandDndDropPosition,
}

struct PendingFileDrag {
    window: WindowKey,
    session_id: WaylandFileDragSessionId,
    paths: Vec<PathBuf>,
    icon: WaylandFileDragIcon,
    requested_at: Instant,
}

#[derive(Clone)]
struct PointerPress {
    pointer: WlPointer,
    surface: wl_surface::WlSurface,
    serial: u32,
}

/// 线程本体：建好各 seat 的设备、把请求发出去，经 `ready` 告诉 [`WaylandDataDevice::connect`]，再进事件循环。
fn run_worker(
    display_ptr: usize,
    commands: Channel<Command>,
    shutdown: Channel<()>,
    ready: mpsc::SyncSender<Result<(), WaylandDataDeviceError>>,
) {
    let mut event_loop = match EventLoop::try_new() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            let _ = ready.send(Err(setup_error("event-loop", error)));
            return;
        }
    };
    let mut worker = match start_worker(display_ptr, &mut event_loop, commands, shutdown) {
        Ok(worker) => worker,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    tracing::debug!("Wayland data device worker started");
    if let Err(error) = event_loop.run(None, &mut worker, |_| {}) {
        let details = setup_error("dispatch", error).to_string();
        for window in &worker.windows {
            let _ = window
                .events
                .send(WaylandDndEvent::RuntimeFailed(details.clone()));
        }
    }
}

fn start_worker(
    display_ptr: usize,
    event_loop: &mut EventLoop<'static, DataDeviceWorker>,
    commands: Channel<Command>,
    shutdown: Channel<()>,
) -> Result<DataDeviceWorker, WaylandDataDeviceError> {
    // 指针归窗口库，活得比所有窗口久；外部 display 上的 Backend 不负责断开它。
    let backend = unsafe { Backend::from_foreign_display(display_ptr as *mut _) };
    let connection = Connection::from_backend(backend);
    let (globals, mut event_queue) =
        registry_queue_init(&connection).map_err(|error| setup_error("registry", error))?;
    let qh = event_queue.handle();
    let data_device_state = DataDeviceManagerState::bind(&globals, &qh)
        .map_err(|error| setup_error("data-device-manager", format!("{error:?}")))?;
    // 不用 sctk 的合成器状态：它的面要求线程也绑屏幕。线程用不着屏幕，绑了在它退出后还留在
    // 服务端，窗口进屏幕时会被当成空对象发给窗口。
    let compositor: WlCompositor = globals
        .bind(&qh, 1..=6, ())
        .map_err(|error| setup_error("compositor", format!("{error:?}")))?;
    let shm_state = Shm::bind(&globals, &qh)
        .map_err(|error| setup_error("shared-memory", format!("{error:?}")))?;
    let drag_icon_pool = SlotPool::new(INITIAL_DRAG_ICON_POOL_BYTES, &shm_state)
        .map_err(|error| setup_error("drag-icon-pool", error))?;
    let mut worker = DataDeviceWorker {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        compositor,
        shm_state,
        data_device_state,
        primary_selection_state: PrimarySelectionManagerState::bind(&globals, &qh).ok(),
        drag_icon_pool,
        connection: connection.clone(),
        seat_objects: Vec::new(),
        input_seat: None,
        windows: Vec::new(),
        drag_sources: Vec::new(),
        active_drop_target: None,
        clipboard: None,
        primary: None,
        loop_handle: event_loop.handle(),
        pending_file_drag: None,
        active_left_press: None,
    };
    // 绑了 seat 要再往返一次才知道它有什么，各 seat 的设备在那时建；请求发出去以后窗口第一次提交才
    // 轮得到，合成器第一次把焦点给这个程序时设备已经在了。
    event_queue
        .roundtrip(&mut worker)
        .map_err(|error| setup_error("seats", error))?;
    connection
        .flush()
        .map_err(|error| setup_error("flush", error))?;

    WaylandSource::new(connection, event_queue)
        .insert(event_loop.handle())
        .map_err(|error| setup_error("wayland-source", error))?;
    event_loop
        .handle()
        .insert_source(commands, move |event, _, worker| {
            if let channel::Event::Msg(command) = event {
                worker.receive_command(command, &qh);
            }
        })
        .map_err(|error| setup_error("command-channel", error))?;
    let signal = event_loop.get_signal();
    event_loop
        .handle()
        .insert_source(shutdown, move |_, _, _| signal.stop())
        .map_err(|error| setup_error("shutdown-channel", error))?;
    Ok(worker)
}

fn setup_error(stage: &'static str, error: impl std::fmt::Display) -> WaylandDataDeviceError {
    WaylandDataDeviceError::Setup {
        stage,
        details: error.to_string(),
    }
}

impl DataDeviceWorker {
    fn receive_command(&mut self, command: Command, qh: &QueueHandle<Self>) {
        match command {
            Command::AttachWindow {
                window,
                surface_ptr,
                acceptance,
                events,
                attached,
            } => {
                let _ = attached.send(self.attach_window(window, surface_ptr, acceptance, events));
            }
            Command::DetachWindow { window, detached } => {
                self.detach_window(window);
                let _ = detached.send(());
            }
            Command::StartFileDrag {
                window,
                session_id,
                paths,
                icon,
            } => self.request_file_drag(qh, window, session_id, paths, icon),
            Command::WriteSelection { target, content } => {
                self.write_selection(qh, target, content);
            }
            Command::SelectionFormats { target, formats } => {
                formats(self.selection_formats(target))
            }
            Command::ReadSelection { target, mime, read } => {
                self.read_selection(target, mime, read)
            }
        }
    }

    fn attach_window(
        &mut self,
        key: WindowKey,
        surface_ptr: usize,
        acceptance: DropAcceptance,
        events: UnboundedSender<WaylandDndEvent>,
    ) -> Result<(), WaylandDataDeviceError> {
        // 面归窗口库；窗口关掉之前会先摘下（`WaylandWindowDnd` drop），这里只在它活着时用。
        let surface_id = unsafe {
            ObjectId::from_ptr(wl_surface::WlSurface::interface(), surface_ptr as *mut _)
        }
        .map_err(|error| setup_error("surface-id", error))?;
        let surface = wl_surface::WlSurface::from_id(&self.connection, surface_id)
            .map_err(|error| setup_error("surface-proxy", error))?;
        self.windows.push(AttachedWindow {
            key,
            surface,
            acceptance,
            events,
        });
        Ok(())
    }

    /// 窗口要关了：之后不再碰它的面。从它拖出去的拖动由合成器收尾，结果没人收。
    fn detach_window(&mut self, key: WindowKey) {
        let Some(position) = self.windows.iter().position(|window| window.key == key) else {
            return;
        };
        let window = self.windows.remove(position);
        if self
            .active_left_press
            .as_ref()
            .is_some_and(|press| press.surface == window.surface)
        {
            self.active_left_press = None;
        }
        if self
            .pending_file_drag
            .as_ref()
            .is_some_and(|request| request.window == key)
        {
            self.pending_file_drag = None;
        }
        if self
            .active_drop_target
            .as_ref()
            .is_some_and(|target| target.window == key)
        {
            self.active_drop_target = None;
        }
    }

    fn window_for_surface(&self, surface: &wl_surface::WlSurface) -> Option<&AttachedWindow> {
        self.windows
            .iter()
            .find(|window| window.surface == *surface)
    }

    fn data_device_for(&self, data_device: &WlDataDevice) -> Option<&DataDevice> {
        self.seat_objects
            .iter()
            .find(|seat_object| seat_object.data_device.inner() == data_device)
            .map(|seat_object| &seat_object.data_device)
    }

    fn ensure_seat_object(&mut self, qh: &QueueHandle<Self>, seat: &WlSeat) -> usize {
        if let Some(index) = self
            .seat_objects
            .iter()
            .position(|seat_object| seat_object.seat == *seat)
        {
            return index;
        }

        let data_device = self.data_device_state.get_data_device(qh, seat);
        let primary_device = self
            .primary_selection_state
            .as_ref()
            .map(|manager| manager.get_selection_device(qh, seat));
        self.seat_objects.push(SeatObject {
            seat: seat.clone(),
            pointer: None,
            keyboard: None,
            data_device,
            primary_device,
            latest_serial: None,
        });
        self.seat_objects.len() - 1
    }

    /// 发给挂着的窗口 `window`；窗口已经摘下时没人收。
    fn emit(&self, window: WindowKey, event: WaylandDndEvent) {
        if let Some(window) = self.windows.iter().find(|attached| attached.key == window) {
            let _ = window.events.send(event);
        }
    }

    fn emit_file_drop_target_event(&self, window: WindowKey, event: WaylandFileDropTargetEvent) {
        self.emit(window, WaylandDndEvent::FileDropTarget(event));
    }

    fn emit_file_drop_failed(
        &self,
        window: WindowKey,
        target_session_id: WaylandFileDropTargetSessionId,
        details: impl Into<String>,
    ) {
        self.emit(
            window,
            WaylandDndEvent::FileDropFailed {
                target_session_id,
                details: details.into(),
            },
        );
    }

    fn finish_active_drop_target_as_left(&mut self) {
        let Some(target) = self.active_drop_target.take() else {
            return;
        };
        self.emit_file_drop_target_event(
            target.window,
            WaylandFileDropTargetEvent::Left {
                target_session_id: target.target_session_id,
            },
        );
    }
}
