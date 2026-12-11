use smithay_client_toolkit::data_device_manager::{
    data_device::DataDeviceHandler, data_offer::DataOfferHandler, data_source::DataSourceHandler,
    WritePipe,
};
use smithay_client_toolkit::delegate_data_device;
use smithay_client_toolkit::delegate_pointer;
use smithay_client_toolkit::delegate_primary_selection;
use smithay_client_toolkit::delegate_registry;
use smithay_client_toolkit::delegate_seat;
use smithay_client_toolkit::delegate_shm;
use smithay_client_toolkit::primary_selection::device::PrimarySelectionDeviceHandler;
use smithay_client_toolkit::primary_selection::selection::PrimarySelectionSourceHandler;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::registry_handlers;
use smithay_client_toolkit::seat::{
    pointer::{PointerEvent, PointerEventKind, PointerHandler, BTN_LEFT},
    Capability, SeatHandler,
};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
    wl_data_source::WlDataSource, wl_pointer::WlPointer, wl_seat::WlSeat, wl_surface,
};
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
    zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
};

use super::payload::{
    drop_origin_for_mime, negotiated_drop_action, send_when_writable, start_drop_reading,
};
use super::{
    ActiveDropTarget, DataDeviceWorker, WaylandDndDropPosition, WaylandFileDragSourceEvent,
    WaylandFileDropTargetEvent, WaylandFileDropTargetSessionId,
};

impl SeatHandler for DataDeviceWorker {
    fn seat_state(&mut self) -> &mut smithay_client_toolkit::seat::SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        let seat_index = self.ensure_seat_object(qh, &seat);
        let seat_object = &mut self.seat_objects[seat_index];
        match capability {
            Capability::Pointer if seat_object.pointer.is_none() => {
                seat_object.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            }
            Capability::Keyboard if seat_object.keyboard.is_none() => {
                seat_object.keyboard = Some(seat.get_keyboard(qh, seat.clone()));
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        let Some(seat_object) = self
            .seat_objects
            .iter_mut()
            .find(|seat_object| seat_object.seat == seat)
        else {
            return;
        };
        // 数据设备、主选区设备不跟着放（见 `SeatObject`）。
        match capability {
            Capability::Pointer => seat_object.release_pointer(),
            Capability::Keyboard => seat_object.release_keyboard(),
            _ => {}
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, seat: WlSeat) {
        if self.input_seat.as_ref() == Some(&seat) {
            self.input_seat = None;
        }
        self.seat_objects
            .retain(|seat_object| seat_object.seat != seat);
    }
}

impl PointerHandler for DataDeviceWorker {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        let seat = self
            .seat_objects
            .iter()
            .find(|seat_object| seat_object.pointer.as_ref() == Some(pointer))
            .map(|seat_object| seat_object.seat.clone());
        for event in events {
            // 本进程任何一个窗口上的进入、按下、松开都是用户在用这个 seat，serial 都能用来放剪贴板
            // （附属窗口里点「复制」也是）。
            let serial = match event.kind {
                PointerEventKind::Enter { serial }
                | PointerEventKind::Press { serial, .. }
                | PointerEventKind::Release { serial, .. } => serial,
                _ => continue,
            };
            if let Some(seat) = &seat {
                self.note_input(seat, serial);
            }
            if self.window_for_surface(&event.surface).is_none() {
                continue;
            }
            match event.kind {
                PointerEventKind::Press { button, .. } if button == BTN_LEFT => {
                    self.remember_pointer_press(qh, pointer, &event.surface, serial);
                }
                PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                    self.clear_pointer_press(serial);
                }
                _ => {}
            }
        }
    }
}

impl DataDeviceHandler for DataDeviceWorker {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        data_device: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &wl_surface::WlSurface,
    ) {
        let Some(data_device) = self.data_device_for(data_device) else {
            return;
        };
        let Some(offer) = data_device.data().drag_offer() else {
            return;
        };
        self.finish_active_drop_target_as_left();
        let own_drag = self.active_file_drag_session_id();
        // 没挂上的窗口（附属窗口）不收拖放。
        let accepted = self.window_for_surface(surface).and_then(|window| {
            offer
                .with_mime_types(|mime_types| {
                    start_drop_reading(mime_types, own_drag, window.acceptance)
                })
                .map(|reading| (window.key, reading))
        });
        let Some((window, (reading, mime_type))) = accepted else {
            offer.accept_mime_type(offer.serial, None);
            offer.set_actions(DndAction::empty(), DndAction::empty());
            return;
        };
        let target_session_id = WaylandFileDropTargetSessionId::unique();
        let origin = match drop_origin_for_mime(&mime_type, own_drag) {
            Ok(origin) => origin,
            Err(error) => {
                self.emit_file_drop_failed(window, target_session_id, error.to_string());
                offer.accept_mime_type(offer.serial, None);
                offer.set_actions(DndAction::empty(), DndAction::empty());
                return;
            }
        };
        let position = WaylandDndDropPosition { x, y };
        self.active_drop_target = Some(ActiveDropTarget {
            window,
            target_session_id,
            origin,
            mime_type: mime_type.clone(),
            reading,
            position,
        });
        self.emit_file_drop_target_event(
            window,
            WaylandFileDropTargetEvent::Entered {
                target_session_id,
                origin,
                position,
            },
        );

        let action = negotiated_drop_action(&mime_type);
        offer.accept_mime_type(offer.serial, Some(mime_type));
        offer.set_actions(action, action);
    }

    fn leave(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _data_device: &WlDataDevice) {
        self.finish_active_drop_target_as_left();
    }

    fn motion(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _data_device: &WlDataDevice,
        x: f64,
        y: f64,
    ) {
        let Some(target) = &mut self.active_drop_target else {
            return;
        };
        let position = WaylandDndDropPosition { x, y };
        target.position = position;
        let (window, target_session_id) = (target.window, target.target_session_id);
        self.emit_file_drop_target_event(
            window,
            WaylandFileDropTargetEvent::Moved {
                target_session_id,
                position,
            },
        );
    }

    /// 剪贴板的 offer 由 sctk 记在设备上，读时再取。
    fn selection(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _data_device: &WlDataDevice,
    ) {
    }

    fn drop_performed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        data_device: &WlDataDevice,
    ) {
        let Some(data_device) = self.data_device_for(data_device) else {
            return;
        };
        let Some(offer) = data_device.data().drag_offer() else {
            return;
        };
        let Some(target) = self.active_drop_target.take() else {
            offer.finish();
            offer.destroy();
            return;
        };
        self.emit_file_drop_target_event(
            target.window,
            WaylandFileDropTargetEvent::Dropped {
                target_session_id: target.target_session_id,
                position: Some(target.position),
            },
        );
        let action = negotiated_drop_action(&target.mime_type);
        offer.accept_mime_type(offer.serial, Some(target.mime_type.clone()));
        offer.set_actions(action, action);
        self.register_drop_read(offer, target);
    }
}

impl DataOfferHandler for DataDeviceWorker {
    /// 拖动来源改了它给的动作：按进入时定下的格式重新协商；进入时没收的照旧不收。
    fn source_actions(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        offer: &mut smithay_client_toolkit::data_device_manager::data_offer::DragOffer,
        _actions: DndAction,
    ) {
        let action = self
            .active_drop_target
            .as_ref()
            .filter(|target| {
                self.window_for_surface(&offer.surface)
                    .is_some_and(|window| window.key == target.window)
            })
            .map_or(DndAction::empty(), |target| {
                negotiated_drop_action(&target.mime_type)
            });
        offer.set_actions(action, action);
    }

    fn selected_action(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _offer: &mut smithay_client_toolkit::data_device_manager::data_offer::DragOffer,
        _actions: DndAction,
    ) {
    }
}

impl DataSourceHandler for DataDeviceWorker {
    fn accept_mime(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
        _mime: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        write_pipe: WritePipe,
    ) {
        let Some(drag_session) = self.file_drag_session_for_source(source) else {
            self.send_clipboard(source, &mime, write_pipe);
            return;
        };
        if let Some(payload) = drag_session.payload.for_mime(&mime) {
            tracing::debug!(mime, "Wayland drag target requested payload");
            send_when_writable(&self.loop_handle, write_pipe, payload);
        }
    }

    fn cancelled(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, source: &WlDataSource) {
        if self.clipboard_cancelled(source) {
            return;
        }
        let Some(drag_session) = self.take_file_drag_session(source) else {
            return;
        };
        tracing::debug!(
            session_id = %drag_session.session_id,
            "Wayland file drag source cancelled"
        );
        self.emit_file_drag_source_event(
            drag_session.window,
            WaylandFileDragSourceEvent::Cancelled(drag_session.session_id),
        );
    }

    fn dnd_dropped(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, source: &WlDataSource) {
        let Some(drag_session) = self.file_drag_session_for_source(source) else {
            return;
        };
        let (window, session_id) = (drag_session.window, drag_session.session_id);
        tracing::debug!(%session_id, "Wayland file drag source dropped");
        self.emit_file_drag_source_event(window, WaylandFileDragSourceEvent::Dropped(session_id));
    }

    fn dnd_finished(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, source: &WlDataSource) {
        let Some(drag_session) = self.take_file_drag_session(source) else {
            return;
        };
        tracing::debug!(
            session_id = %drag_session.session_id,
            "Wayland file drag source finished"
        );
        self.emit_file_drag_source_event(
            drag_session.window,
            WaylandFileDragSourceEvent::Finished(drag_session.session_id),
        );
    }

    fn action(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _source: &WlDataSource,
        _action: DndAction,
    ) {
    }
}

impl PrimarySelectionDeviceHandler for DataDeviceWorker {
    /// 主选区的 offer 由 sctk 记在设备上，读时再取。
    fn selection(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _device: &ZwpPrimarySelectionDeviceV1,
    ) {
    }
}

impl PrimarySelectionSourceHandler for DataDeviceWorker {
    fn send_request(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
        mime: String,
        write_pipe: WritePipe,
    ) {
        self.send_primary(source, &mime, write_pipe);
    }

    fn cancelled(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
    ) {
        self.primary_cancelled(source);
    }
}

impl ShmHandler for DataDeviceWorker {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm_state
    }
}

impl ProvidesRegistryState for DataDeviceWorker {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![smithay_client_toolkit::seat::SeatState];
}

wayland_client::delegate_noop!(DataDeviceWorker: WlCompositor);
// 拖动图标面：进出屏幕、缩放这些事件都用不着。
wayland_client::delegate_noop!(DataDeviceWorker: ignore wl_surface::WlSurface);
delegate_shm!(DataDeviceWorker);
delegate_seat!(DataDeviceWorker);
delegate_pointer!(DataDeviceWorker);
delegate_data_device!(DataDeviceWorker);
delegate_primary_selection!(DataDeviceWorker);
delegate_registry!(DataDeviceWorker);
