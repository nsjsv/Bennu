#[cfg(test)]
mod connection_tests;
mod drag_icon;
mod handlers;
mod payload;
mod source_session;
mod target_session;
#[cfg(test)]
mod tests;

use payload::DragPayload;

use crate::dropped_content::{
    DropAcceptance, DropReading, DropStep, DroppedPayload, MAX_DROPPED_CONTENT_BYTES,
};
use source_session::WaylandDndCommand;
pub use source_session::{
    WaylandDndCommandError, WaylandDndController, WaylandFileDragIcon, WaylandFileDragIconError,
    WaylandFileDragSessionId, WaylandFileDragSourceEvent,
};
pub use target_session::WaylandFileDropTargetSessionId;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use smithay_client_toolkit::data_device_manager::{
    data_device::DataDevice, data_offer::DragOffer, data_source::DragSource, DataDeviceManagerState,
};
use smithay_client_toolkit::reexports::calloop::channel::{self, Channel};
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, LoopHandle, PostAction};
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
    wl_pointer::WlPointer, wl_seat::WlSeat, wl_surface,
};
use wayland_client::{Connection, Proxy, QueueHandle};

use self::drag_icon::{WaylandDragIconSurface, INITIAL_DRAG_ICON_POOL_BYTES};
use crate::file_clipboard::{FileClipboardPayloadError, URI_LIST_MIME};
use crate::file_dnd_runtime::{file_dnd_runtime, FileDndRuntime};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WaylandDndWindowHandle {
    pub display_ptr: usize,
    pub surface_ptr: usize,
}

impl WaylandDndWindowHandle {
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
    #[error("could not start Wayland drag-and-drop worker: {source}")]
    ThreadSpawn {
        #[source]
        source: std::io::Error,
    },
    #[error("could not initialize Wayland drag-and-drop at {stage}: {details}")]
    Setup {
        stage: &'static str,
        details: String,
    },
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

pub fn spawn_wayland_file_dnd(
    window_handle: WaylandDndWindowHandle,
    controller: Arc<WaylandDndController>,
    acceptance: DropAcceptance,
    event_sender: UnboundedSender<WaylandDndEvent>,
) -> Result<FileDndRuntime, WaylandDndError> {
    let (runtime, shutdown) = file_dnd_runtime();
    thread::Builder::new()
        .name("wayland-file-dnd".to_owned())
        .spawn(move || {
            if let Err(error) = run_wayland_file_dnd(
                window_handle,
                controller,
                acceptance,
                event_sender.clone(),
                shutdown,
            ) {
                let _ = event_sender.send(WaylandDndEvent::RuntimeFailed(error.to_string()));
            }
        })
        .map_err(|source| WaylandDndError::ThreadSpawn { source })?;
    Ok(runtime)
}

struct WaylandFileDnd {
    registry_state: RegistryState,
    seat_state: SeatState,
    compositor: WlCompositor,
    shm_state: Shm,
    data_device_state: DataDeviceManagerState,
    drag_icon_pool: SlotPool,
    surface: wl_surface::WlSurface,
    seat_objects: Vec<SeatObject>,
    drag_sources: Vec<DragSession>,
    drop_reads: Vec<DropRead>,
    active_drop_target: Option<ActiveDropTarget>,
    loop_handle: LoopHandle<'static, WaylandFileDnd>,
    pending_file_drag: Option<PendingFileDrag>,
    active_left_press: Option<PointerPress>,
    event_sender: UnboundedSender<WaylandDndEvent>,
    acceptance: DropAcceptance,
}

struct SeatObject {
    seat: WlSeat,
    pointer: Option<WlPointer>,
    data_device: DataDevice,
}

impl SeatObject {
    fn release_pointer(&mut self) {
        if let Some(pointer) = self.pointer.take().filter(|pointer| pointer.version() >= 3) {
            pointer.release();
        }
    }
}

/// seat 没了、线程退出时把指针和 seat 交还给服务端：连接是和窗口共用的，丢掉代理只在本进程这头
/// 销毁，服务端的对象还在、事件照发（指针每动一下都多发一份）。数据设备 sctk 在 drop 时自己交还。
impl Drop for SeatObject {
    fn drop(&mut self) {
        self.release_pointer();
        if self.seat.version() >= 5 {
            self.seat.release();
        }
    }
}

struct DragSession {
    session_id: WaylandFileDragSessionId,
    source: DragSource,
    payload: DragPayload,
    _icon_surface: WaylandDragIconSurface,
}

#[derive(Clone)]
struct ActiveDropTarget {
    target_session_id: WaylandFileDropTargetSessionId,
    origin: WaylandDndDropOrigin,
    /// 先读的格式（悬停时接受的就是它）。
    mime_type: String,
    reading: DropReading,
    position: WaylandDndDropPosition,
}

struct PendingFileDrag {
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

struct DropRead {
    offer: DragOffer,
    target_session_id: WaylandFileDropTargetSessionId,
    mime_type: String,
    reading: DropReading,
    origin: WaylandDndDropOrigin,
    data: Vec<u8>,
    position: Option<WaylandDndDropPosition>,
}

fn run_wayland_file_dnd(
    window_handle: WaylandDndWindowHandle,
    controller: Arc<WaylandDndController>,
    acceptance: DropAcceptance,
    event_sender: UnboundedSender<WaylandDndEvent>,
    shutdown: Channel<()>,
) -> Result<(), WaylandDndError> {
    let commands = controller
        .take_command_receiver()
        .ok_or_else(|| setup_error("command-receiver", "command receiver was already taken"))?;
    let (conn, surface) = unsafe { wayland_connection_from_raw_handle(window_handle) }?;
    let (globals, event_queue) =
        registry_queue_init(&conn).map_err(|error| setup_error("registry", error))?;
    let qh = event_queue.handle();
    let mut event_loop = EventLoop::try_new().map_err(|error| setup_error("event-loop", error))?;
    WaylandSource::new(conn, event_queue)
        .insert(event_loop.handle())
        .map_err(|error| setup_error("wayland-source", error))?;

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
    let mut dnd = WaylandFileDnd {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        compositor,
        shm_state,
        data_device_state,
        drag_icon_pool,
        surface,
        seat_objects: Vec::new(),
        drag_sources: Vec::new(),
        drop_reads: Vec::new(),
        active_drop_target: None,
        loop_handle: event_loop.handle(),
        pending_file_drag: None,
        active_left_press: None,
        event_sender,
        acceptance,
    };

    tracing::debug!(
        controller_id = controller.id(),
        "Wayland file drag-and-drop worker started"
    );

    let command_qh = qh.clone();
    event_loop
        .handle()
        .insert_source(commands, move |event, _, dnd| {
            if let channel::Event::Msg(command) = event {
                dnd.receive_command(command, &command_qh);
            }
        })
        .map_err(|error| setup_error("command-channel", error))?;
    let signal = event_loop.get_signal();
    event_loop
        .handle()
        .insert_source(shutdown, move |_, _, _| signal.stop())
        .map_err(|error| setup_error("shutdown-channel", error))?;
    event_loop
        .run(None, &mut dnd, |_| {})
        .map_err(|error| setup_error("dispatch", error))
}

unsafe fn wayland_connection_from_raw_handle(
    window_handle: WaylandDndWindowHandle,
) -> Result<(Connection, wl_surface::WlSurface), WaylandDndError> {
    // raw-window-handle 的指针生命周期由 Iced/winit 拥有，这里只在同一 wl_display 上创建代理。
    let backend = unsafe { Backend::from_foreign_display(window_handle.display_ptr as *mut _) };
    let conn = Connection::from_backend(backend);
    let surface_id = unsafe {
        ObjectId::from_ptr(
            wl_surface::WlSurface::interface(),
            window_handle.surface_ptr as *mut _,
        )
    }
    .map_err(|error| setup_error("surface-id", error))?;
    let surface = wl_surface::WlSurface::from_id(&conn, surface_id)
        .map_err(|error| setup_error("surface-proxy", error))?;
    Ok((conn, surface))
}

fn setup_error(stage: &'static str, error: impl std::fmt::Display) -> WaylandDndError {
    WaylandDndError::Setup {
        stage,
        details: error.to_string(),
    }
}

impl WaylandFileDnd {
    fn receive_command(&mut self, command: WaylandDndCommand, qh: &QueueHandle<Self>) {
        match command {
            WaylandDndCommand::StartFileDrag {
                session_id,
                paths,
                icon,
            } => {
                tracing::debug!(
                    %session_id,
                    path_count = paths.len(),
                    "Wayland file drag request received"
                );
                let requested_at = Instant::now();
                // 请求要等一次可用的指针按下才能开始。定时器只负责到点叫醒线程；
                // 到点时是不是同一个请求、是否真的过期，由 expire 自己按时间判断，
                // 所以被替换或已开始的请求留下的定时器醒来也只是空跑一次。
                self.loop_handle
                    .insert_source(
                        Timer::from_deadline(requested_at + DRAG_REQUEST_TTL),
                        |_, _, dnd| {
                            dnd.expire_pending_file_drag();
                            TimeoutAction::Drop
                        },
                    )
                    .expect("calloop timers register without touching the poller");
                let request = PendingFileDrag {
                    session_id,
                    paths,
                    icon,
                    requested_at,
                };
                if let Some(replaced) = self.pending_file_drag.replace(request) {
                    self.reject_file_drag_request(
                        replaced,
                        "Wayland file drag request was replaced before it started",
                    );
                }
                self.start_pending_file_drag(qh);
            }
        }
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
        self.seat_objects.push(SeatObject {
            seat: seat.clone(),
            pointer: None,
            data_device,
        });
        self.seat_objects.len() - 1
    }

    fn data_device_for(&self, data_device: &WlDataDevice) -> Option<&DataDevice> {
        self.seat_objects
            .iter()
            .find(|seat_object| seat_object.data_device.inner() == data_device)
            .map(|seat_object| &seat_object.data_device)
    }

    fn remember_pointer_press(
        &mut self,
        qh: &QueueHandle<Self>,
        pointer: &WlPointer,
        surface: &wl_surface::WlSurface,
        serial: u32,
    ) {
        self.active_left_press = Some(PointerPress {
            pointer: pointer.clone(),
            surface: surface.clone(),
            serial,
        });
        tracing::debug!(serial, "Wayland pointer press serial captured");
        self.start_pending_file_drag(qh);
    }

    fn clear_pointer_press(&mut self, serial: u32) {
        tracing::debug!(serial, "Wayland pointer release serial observed");
        self.active_left_press = None;
    }

    fn start_pending_file_drag(&mut self, qh: &QueueHandle<Self>) {
        let Some(press) = self.active_left_press.clone() else {
            // 按压记录只在按住期间存在;请求到达时已无按压就立即
            // 拒绝,静默挂起只会拖到 TTL 过期后报出误导性的过期错误。
            let Some(request) = self.pending_file_drag.take() else {
                return;
            };
            self.reject_file_drag_request(
                request,
                "Wayland file drag request arrived after the pointer press was released",
            );
            return;
        };
        if press.surface != self.surface {
            return;
        }
        if self
            .pending_file_drag
            .as_ref()
            .is_some_and(|request| request.requested_at.elapsed() >= DRAG_REQUEST_TTL)
        {
            let expired = self.pending_file_drag.take().expect("expired drag request");
            self.reject_file_drag_request(
                expired,
                "Wayland file drag request expired before a usable pointer press was available",
            );
            return;
        }
        let Some(request) = self.pending_file_drag.take() else {
            return;
        };
        if let Some(active_session_id) = self.active_file_drag_session_id() {
            self.reject_file_drag_request(
                request,
                format!("Wayland file drag source {active_session_id} is still active"),
            );
            return;
        }
        let Some(seat_index) = self
            .seat_objects
            .iter()
            .position(|seat_object| seat_object.pointer.as_ref() == Some(&press.pointer))
        else {
            self.reject_file_drag_request(
                request,
                "Wayland file drag could not identify the seat that owns the pointer",
            );
            return;
        };

        let icon_surface = match WaylandDragIconSurface::create(
            &self.compositor,
            &mut self.drag_icon_pool,
            qh,
            &request.icon,
        ) {
            Ok(icon_surface) => icon_surface,
            Err(error) => {
                self.reject_file_drag_request(request, error.to_string());
                return;
            }
        };
        let payload = DragPayload::new(&request.paths);
        let source = self.data_device_state.create_drag_and_drop_source(
            qh,
            FILE_DRAG_SOURCE_MIME_TYPES.to_vec(),
            FILE_DRAG_SOURCE_ACTIONS,
        );
        source.start_drag(
            &self.seat_objects[seat_index].data_device,
            &press.surface,
            Some(icon_surface.wl_surface()),
            press.serial,
        );
        tracing::debug!(
            %request.session_id,
            serial = press.serial,
            path_count = request.paths.len(),
            "Wayland file drag started"
        );
        let session_id = request.session_id;
        self.drag_sources.push(DragSession {
            session_id,
            source,
            payload,
            _icon_surface: icon_surface,
        });
        self.emit_file_drag_source_event(WaylandFileDragSourceEvent::Started(session_id));
    }

    fn expire_pending_file_drag(&mut self) {
        let request_is_fresh = self
            .pending_file_drag
            .as_ref()
            .is_none_or(|request| request.requested_at.elapsed() < DRAG_REQUEST_TTL);
        if request_is_fresh {
            return;
        }
        let expired = self.pending_file_drag.take().expect("expired drag request");
        self.reject_file_drag_request(
            expired,
            "Wayland file drag request expired before a usable pointer press was available",
        );
    }

    fn reject_file_drag_request(&self, request: PendingFileDrag, details: impl Into<String>) {
        let details = details.into();
        tracing::warn!(
            %request.session_id,
            path_count = request.paths.len(),
            %details,
            "Wayland file drag request rejected"
        );
        self.emit_file_drag_source_event(WaylandFileDragSourceEvent::Rejected {
            session_id: request.session_id,
            details,
        });
    }

    fn emit_file_drag_source_event(&self, event: WaylandFileDragSourceEvent) {
        let _ = self
            .event_sender
            .send(WaylandDndEvent::FileDragSource(event));
    }

    fn active_file_drag_session_id(&self) -> Option<WaylandFileDragSessionId> {
        self.drag_sources
            .first()
            .map(|drag_session| drag_session.session_id)
    }

    fn emit_file_drop_target_event(&self, event: WaylandFileDropTargetEvent) {
        let _ = self
            .event_sender
            .send(WaylandDndEvent::FileDropTarget(event));
    }

    fn finish_active_drop_target_as_left(&mut self) {
        let Some(target) = self.active_drop_target.take() else {
            return;
        };
        self.emit_file_drop_target_event(WaylandFileDropTargetEvent::Left {
            target_session_id: target.target_session_id,
        });
    }

    fn emit_file_drop_failed(
        &self,
        target_session_id: WaylandFileDropTargetSessionId,
        details: impl Into<String>,
    ) {
        let _ = self.event_sender.send(WaylandDndEvent::FileDropFailed {
            target_session_id,
            details: details.into(),
        });
    }

    fn register_drop_read(&mut self, offer: DragOffer, target: ActiveDropTarget) {
        let ActiveDropTarget {
            target_session_id,
            origin,
            mime_type,
            reading,
            position,
        } = target;
        self.read_drop_mime(DropRead {
            offer,
            target_session_id,
            mime_type,
            reading,
            origin,
            data: Vec::new(),
            position: Some(position),
        });
    }

    /// 读 `drop_read.mime_type`；同一次拖放可以接着读别的格式（offer 一直留到读完）。
    fn read_drop_mime(&mut self, drop_read: DropRead) {
        let offer = drop_read.offer.clone();
        let target_session_id = drop_read.target_session_id;
        let read_pipe = match offer.receive(drop_read.mime_type.clone()) {
            Ok(read_pipe) => read_pipe,
            Err(error) => {
                self.emit_file_drop_failed(
                    target_session_id,
                    format!(
                        "could not receive Wayland drag payload for {}: {error:?}",
                        drop_read.mime_type
                    ),
                );
                offer.finish();
                offer.destroy();
                return;
            }
        };

        self.drop_reads.push(drop_read);

        let offer_key = offer.clone();
        if let Err(error) = self
            .loop_handle
            .insert_source(read_pipe, move |_, file, state| {
                state.read_drop_payload(&offer_key, file)
            })
        {
            self.drop_reads.retain(|read| read.offer != offer);
            self.emit_file_drop_failed(
                target_session_id,
                format!("could not register Wayland drag payload reader: {error}"),
            );
            offer.finish();
            offer.destroy();
        }
    }

    fn read_drop_payload(
        &mut self,
        offer_key: &DragOffer,
        file: &mut smithay_client_toolkit::reexports::calloop::generic::NoIoDrop<fs::File>,
    ) -> PostAction {
        let Some(position) = self
            .drop_reads
            .iter()
            .position(|read| &read.offer == offer_key)
        else {
            return PostAction::Continue;
        };
        let mut drop_read = self.drop_reads.remove(position);
        let mut consumed = 0;

        let read_outcome = {
            let file = unsafe { file.get_mut() };
            let mut reader = BufReader::new(file);
            match reader.fill_buf() {
                Ok([]) => DropReadOutcome::Finished,
                Ok(buffer) if drop_read.data.len() + buffer.len() > MAX_DROPPED_CONTENT_BYTES => {
                    DropReadOutcome::Failed(std::io::Error::other(format!(
                        "it is larger than {} MB",
                        MAX_DROPPED_CONTENT_BYTES / 1024 / 1024
                    )))
                }
                Ok(buffer) => {
                    drop_read.data.extend_from_slice(buffer);
                    consumed = buffer.len();
                    DropReadOutcome::Continue
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                    DropReadOutcome::Continue
                }
                Err(error) => DropReadOutcome::Failed(error),
            }
            .also_consume(&mut reader, consumed)
        };

        match read_outcome {
            DropReadOutcome::Continue => {
                self.drop_reads.push(drop_read);
                PostAction::Continue
            }
            DropReadOutcome::Finished => {
                self.finish_drop_read(drop_read);
                PostAction::Remove
            }
            DropReadOutcome::Failed(error) => {
                self.emit_file_drop_failed(
                    drop_read.target_session_id,
                    format!("could not read Wayland drag payload: {error}"),
                );
                drop_read.offer.finish();
                drop_read.offer.destroy();
                PostAction::Remove
            }
        }
    }

    fn finish_drop_read(&mut self, mut drop_read: DropRead) {
        let step = drop_read.reading.accept(
            &drop_read.mime_type,
            &drop_read.data,
            INTERNAL_FILE_DRAG_MIME,
        );
        match step {
            DropStep::Read(next) => {
                drop_read.mime_type = next;
                drop_read.data.clear();
                self.read_drop_mime(drop_read);
                return;
            }
            DropStep::Finished(Ok(payload)) => {
                let _ = self
                    .event_sender
                    .send(WaylandDndEvent::FilesDropped(WaylandDndFileDrop {
                        target_session_id: drop_read.target_session_id,
                        payload,
                        origin: drop_read.origin,
                        position: drop_read.position,
                    }));
            }
            DropStep::Finished(Err(error)) => {
                self.emit_file_drop_failed(drop_read.target_session_id, error);
            }
        }
        drop_read.offer.finish();
        drop_read.offer.destroy();
    }

    fn file_drag_session_id_for_source(
        &self,
        source: &wayland_client::protocol::wl_data_source::WlDataSource,
    ) -> Option<WaylandFileDragSessionId> {
        self.drag_sources
            .iter()
            .find(|drag_session| drag_session.source.inner() == source)
            .map(|drag_session| drag_session.session_id)
    }

    fn take_file_drag_session(
        &mut self,
        source: &wayland_client::protocol::wl_data_source::WlDataSource,
    ) -> Option<DragSession> {
        let position = self
            .drag_sources
            .iter()
            .position(|drag_session| drag_session.source.inner() == source)?;
        let drag_session = self.drag_sources.remove(position);
        Some(drag_session)
    }
}

enum DropReadOutcome {
    Continue,
    Finished,
    Failed(std::io::Error),
}

impl DropReadOutcome {
    fn also_consume<R: BufRead>(self, reader: &mut R, consumed: usize) -> Self {
        if consumed > 0 {
            reader.consume(consumed);
        }
        self
    }
}
