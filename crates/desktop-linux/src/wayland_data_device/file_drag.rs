//! 从窗口拖出文件：请求先等一次那个窗口上的左键按下，拿它的 serial 开始拖动。

use std::path::PathBuf;
use std::time::Instant;

use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use wayland_client::protocol::{wl_data_source::WlDataSource, wl_pointer::WlPointer, wl_surface};
use wayland_client::QueueHandle;

use super::drag_icon::WaylandDragIconSurface;
use super::handle::WindowKey;
use super::{
    DataDeviceWorker, DragPayload, DragSession, PendingFileDrag, PointerPress, WaylandDndEvent,
    WaylandFileDragIcon, WaylandFileDragSessionId, WaylandFileDragSourceEvent, DRAG_REQUEST_TTL,
    FILE_DRAG_SOURCE_ACTIONS, FILE_DRAG_SOURCE_MIME_TYPES,
};

impl DataDeviceWorker {
    pub(super) fn request_file_drag(
        &mut self,
        qh: &QueueHandle<Self>,
        window: WindowKey,
        session_id: WaylandFileDragSessionId,
        paths: Vec<PathBuf>,
        icon: WaylandFileDragIcon,
    ) {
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
                |_, _, worker| {
                    worker.expire_pending_file_drag();
                    TimeoutAction::Drop
                },
            )
            .expect("calloop timers register without touching the poller");
        let request = PendingFileDrag {
            window,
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

    pub(super) fn remember_pointer_press(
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

    pub(super) fn clear_pointer_press(&mut self, serial: u32) {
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
        let Some(request_window) = self
            .pending_file_drag
            .as_ref()
            .map(|request| request.window)
        else {
            return;
        };
        if self
            .window_for_surface(&press.surface)
            .is_none_or(|window| window.key != request_window)
        {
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
            window: request.window,
            session_id,
            source,
            payload,
            _icon_surface: icon_surface,
        });
        self.emit_file_drag_source_event(
            request.window,
            WaylandFileDragSourceEvent::Started(session_id),
        );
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
        self.emit_file_drag_source_event(
            request.window,
            WaylandFileDragSourceEvent::Rejected {
                session_id: request.session_id,
                details,
            },
        );
    }

    pub(super) fn emit_file_drag_source_event(
        &self,
        window: WindowKey,
        event: WaylandFileDragSourceEvent,
    ) {
        self.emit(window, WaylandDndEvent::FileDragSource(event));
    }

    pub(super) fn active_file_drag_session_id(&self) -> Option<WaylandFileDragSessionId> {
        self.drag_sources
            .first()
            .map(|drag_session| drag_session.session_id)
    }

    pub(super) fn file_drag_session_for_source(
        &self,
        source: &WlDataSource,
    ) -> Option<&DragSession> {
        self.drag_sources
            .iter()
            .find(|drag_session| drag_session.source.inner() == source)
    }

    pub(super) fn take_file_drag_session(&mut self, source: &WlDataSource) -> Option<DragSession> {
        let position = self
            .drag_sources
            .iter()
            .position(|drag_session| drag_session.source.inner() == source)?;
        Some(self.drag_sources.remove(position))
    }
}
