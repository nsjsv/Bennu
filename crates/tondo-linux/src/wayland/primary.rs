//! 主选区（选好的字，别处按中键粘贴）：zwp-primary-selection-v1。和剪贴板一样，一个程序在一个座位上一个设备、
//! 键盘一出现就建，放的时候用最近一次输入的序号。
//!
//! 每选好一次换一次内容：还占着主选区时只换自己留着的字，不再经合成器（Shift 加方向键每按一下都选好一次）。
//! 自己占着时中键粘贴直接给自己留着的，不经合成器绕一圈。

use smithay_client_toolkit::data_device_manager::WritePipe;
use smithay_client_toolkit::delegate_primary_selection;
use smithay_client_toolkit::primary_selection::device::{
    PrimarySelectionDevice, PrimarySelectionDeviceHandler,
};
use smithay_client_toolkit::primary_selection::selection::{
    PrimarySelectionSource, PrimarySelectionSourceHandler,
};
use smithay_client_toolkit::primary_selection::PrimarySelectionManagerState;
use tondo::{InputEvent, Transfer, TransferKinds, WindowId};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1;
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1;

use super::window::Client;
use crate::transfer::{decode, encode, mimes, pick, requested};

pub(crate) struct Primary {
    manager: Option<PrimarySelectionManagerState>,
    device: Option<PrimarySelectionDevice>,
    /// 自己放进主选区的（还没被别人顶掉）。
    selected: Option<(PrimarySelectionSource, Transfer)>,
}

impl Primary {
    pub(crate) fn bind(globals: &GlobalList, queue: &QueueHandle<Client>) -> Self {
        Self {
            manager: PrimarySelectionManagerState::bind(globals, queue).ok(),
            device: None,
            selected: None,
        }
    }

    pub(crate) fn add_seat(&mut self, seat: &WlSeat, queue: &QueueHandle<Client>) {
        if let (Some(manager), None) = (&self.manager, &self.device) {
            self.device = Some(manager.get_selection_device(queue, seat));
        }
    }
}

impl Client {
    pub(crate) fn select_primary(&mut self, text: String) {
        let primary = &mut self.transfers.primary;
        if let Some((_, own)) = &mut primary.selected {
            *own = Transfer::Text(text);
            return;
        }
        let (Some(manager), Some(device)) = (&primary.manager, &primary.device) else {
            return;
        };
        let transfer = Transfer::Text(text);
        let source = manager.create_selection_source(&self.queue, mimes(&transfer));
        source.set_selection(device, self.transfers.serial);
        primary.selected = Some((source, transfer));
    }

    /// 读主选区，读到了交给要的那个窗口。
    pub(crate) fn paste_primary(&mut self, window: WindowId, wanted: TransferKinds) {
        let primary = &self.transfers.primary;
        if let Some((_, own)) = &primary.selected {
            let Some(mime) = pick(&mimes(own), wanted) else {
                return;
            };
            let pasted = decode(encode(own, &mime), &mime);
            self.loop_handle
                .insert_idle(move |client| client.deliver(window, InputEvent::Pasted(pasted)));
            return;
        }
        let Some(offer) = primary
            .device
            .as_ref()
            .and_then(|device| device.data().selection_offer())
        else {
            return;
        };
        let Some(mime) = offer.with_mime_types(|offered| pick(offered, wanted)) else {
            return;
        };
        if let Ok(pipe) = offer.receive(mime.clone()) {
            self.read_pipe(pipe, window, move |bytes, _| {
                InputEvent::Pasted(decode(bytes, &mime))
            });
        }
    }
}

impl PrimarySelectionDeviceHandler for Client {
    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &ZwpPrimarySelectionDeviceV1,
    ) {
    }
}

impl PrimarySelectionSourceHandler for Client {
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
        mime: String,
        pipe: WritePipe,
    ) {
        let bytes = match &self.transfers.primary.selected {
            Some((own, transfer)) if own.inner() == source => requested(transfer, &mime),
            _ => None,
        };
        if let Some(bytes) = bytes {
            self.write_pipe(pipe, bytes);
        }
    }

    fn cancelled(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
    ) {
        let primary = &mut self.transfers.primary;
        if primary
            .selected
            .as_ref()
            .is_some_and(|(own, _)| own.inner() == source)
        {
            primary.selected = None;
        }
    }
}

delegate_primary_selection!(Client);
