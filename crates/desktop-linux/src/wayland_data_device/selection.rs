//! 剪贴板和主选区：放进去、读出来。
//!
//! 放：用最近一次输入事件（按键、鼠标进出和按下松开）的 serial。合成器只认有键盘焦点的程序放的，
//! 有的还丢掉比当前剪贴板旧的 serial；用户复制总是跟着一次按键或点击，最近那次就是它。
//! 读：剪贴板是自己放的（源还没收到 `cancelled`）时直接给自己放的内容，不经合成器绕一圈：复制后马上
//! 粘贴时合成器可能还没把新 offer 发过来，读 offer 会读到上一份。不是自己的才读当前 offer。

use std::sync::Arc;

use smithay_client_toolkit::data_device_manager::data_source::CopyPasteSource;
use smithay_client_toolkit::data_device_manager::WritePipe;
use smithay_client_toolkit::primary_selection::selection::PrimarySelectionSource;
use wayland_client::protocol::wl_data_source::WlDataSource;
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1;

use super::handle::ReadReply;
use super::payload::send_when_writable;
use super::pipe_read::read_to_end;
use super::{DataDeviceWorker, SeatObject};
use crate::dropped_content::MAX_DROPPED_CONTENT_BYTES;

/// 文字的几种格式，读时按这个先后挑。放文字时每种都给同一份（UTF-8）。
pub(crate) const TEXT_MIME_TYPES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];

/// 标准剪贴板（Ctrl+C、Ctrl+V），或主选区（选中即复制、中键粘贴）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionTarget {
    Clipboard,
    Primary,
}

/// 放进剪贴板的内容：每种格式一份字节，几种格式可以共用一份。
#[derive(Debug, Clone, Default)]
pub struct SelectionContent {
    formats: Vec<(String, Arc<[u8]>)>,
}

impl SelectionContent {
    /// 一段文字，所有文字格式都给它。
    pub fn text(text: String) -> Self {
        let bytes: Arc<[u8]> = text.into_bytes().into();
        TEXT_MIME_TYPES
            .into_iter()
            .fold(Self::default(), |content, mime| {
                content.with_format(mime, bytes.clone())
            })
    }

    pub fn with_format(mut self, mime: &str, bytes: Arc<[u8]>) -> Self {
        self.formats.push((mime.to_owned(), bytes));
        self
    }

    pub fn mime_types(&self) -> Vec<String> {
        self.formats.iter().map(|(mime, _)| mime.clone()).collect()
    }

    pub fn bytes(&self, mime: &str) -> Option<Arc<[u8]>> {
        self.formats
            .iter()
            .find(|(offered, _)| offered == mime)
            .map(|(_, bytes)| bytes.clone())
    }
}

/// 自己放着的剪贴板（或主选区）：源和内容，源收到 `cancelled` 时一起丢掉。
pub(super) struct OwnedSelection<Source> {
    source: Source,
    content: SelectionContent,
}

impl DataDeviceWorker {
    /// 记下 `seat` 上最近一次输入事件的 serial：放剪贴板要用它，也说明用户正在用这个 seat。
    pub(super) fn note_input(&mut self, seat: &WlSeat, serial: u32) {
        if let Some(seat_object) = self
            .seat_objects
            .iter_mut()
            .find(|seat_object| seat_object.seat == *seat)
        {
            seat_object.latest_serial = Some(serial);
            self.input_seat = Some(seat.clone());
        }
    }

    /// 用户正在用的 seat：最近有输入的那个。
    fn input_seat(&self) -> Option<&SeatObject> {
        let seat = self.input_seat.as_ref()?;
        self.seat_objects
            .iter()
            .find(|seat_object| seat_object.seat == *seat)
    }

    pub(super) fn write_selection(
        &mut self,
        qh: &QueueHandle<Self>,
        target: SelectionTarget,
        content: SelectionContent,
    ) {
        let Some((seat, serial)) = self
            .input_seat()
            .and_then(|seat| Some((seat, seat.latest_serial?)))
        else {
            tracing::warn!(?target, "no input event to set the Wayland selection with");
            return;
        };
        match target {
            SelectionTarget::Clipboard => {
                let source = self
                    .data_device_state
                    .create_copy_paste_source(qh, content.mime_types());
                source.set_selection(&seat.data_device, serial);
                self.clipboard = Some(OwnedSelection { source, content });
            }
            SelectionTarget::Primary => {
                let (Some(manager), Some(device)) =
                    (&self.primary_selection_state, &seat.primary_device)
                else {
                    return;
                };
                let source = manager.create_selection_source(qh, content.mime_types());
                source.set_selection(device, serial);
                self.primary = Some(OwnedSelection { source, content });
            }
        }
    }

    pub(super) fn selection_formats(&self, target: SelectionTarget) -> Vec<String> {
        if let Some(content) = self.owned_content(target) {
            return content.mime_types();
        }
        let Some(seat) = self.input_seat() else {
            return Vec::new();
        };
        match target {
            SelectionTarget::Clipboard => seat
                .data_device
                .data()
                .selection_offer()
                .map(|offer| offer.with_mime_types(<[String]>::to_vec)),
            SelectionTarget::Primary => seat
                .primary_device
                .as_ref()
                .and_then(|device| device.data().selection_offer())
                .map(|offer| offer.with_mime_types(<[String]>::to_vec)),
        }
        .unwrap_or_default()
    }

    pub(super) fn read_selection(
        &mut self,
        target: SelectionTarget,
        mime: String,
        read: ReadReply,
    ) {
        if let Some(content) = self.owned_content(target) {
            read(
                content
                    .bytes(&mime)
                    .map(|bytes| bytes.to_vec())
                    .ok_or_else(|| format!("this program's own selection has no {mime}")),
            );
            return;
        }
        let pipe = match self.input_seat() {
            None => Err("no seat has had any input".to_owned()),
            Some(seat) => match target {
                SelectionTarget::Clipboard => seat
                    .data_device
                    .data()
                    .selection_offer()
                    .ok_or_else(|| "the clipboard is empty".to_owned())
                    .and_then(|offer| offer.receive(mime).map_err(|error| format!("{error:?}"))),
                SelectionTarget::Primary => seat
                    .primary_device
                    .as_ref()
                    .and_then(|device| device.data().selection_offer())
                    .ok_or_else(|| "the primary selection is empty".to_owned())
                    .and_then(|offer| offer.receive(mime).map_err(|error| error.to_string())),
            },
        };
        match pipe {
            Ok(pipe) => read_to_end(
                &self.loop_handle,
                pipe,
                MAX_DROPPED_CONTENT_BYTES,
                move |_, result| read(result),
            ),
            Err(error) => read(Err(error)),
        }
    }

    fn owned_content(&self, target: SelectionTarget) -> Option<&SelectionContent> {
        match target {
            SelectionTarget::Clipboard => self.clipboard.as_ref().map(|owned| &owned.content),
            SelectionTarget::Primary => self.primary.as_ref().map(|owned| &owned.content),
        }
    }

    /// 接收方要自己放着的剪贴板里 `mime` 格式的内容；`source` 不是剪贴板的源时返回 `false`。
    pub(super) fn send_clipboard(
        &self,
        source: &WlDataSource,
        mime: &str,
        pipe: WritePipe,
    ) -> bool {
        let Some(owned) = self
            .clipboard
            .as_ref()
            .filter(|owned| owned.source.inner() == source)
        else {
            return false;
        };
        if let Some(bytes) = owned.content.bytes(mime) {
            send_when_writable(&self.loop_handle, pipe, bytes);
        }
        true
    }

    /// 别的程序放了剪贴板：自己放的那份作废。`source` 不是剪贴板的源时返回 `false`。
    pub(super) fn clipboard_cancelled(&mut self, source: &WlDataSource) -> bool {
        let owns = self
            .clipboard
            .as_ref()
            .is_some_and(|owned| owned.source.inner() == source);
        if owns {
            self.clipboard = None;
        }
        owns
    }

    pub(super) fn send_primary(
        &self,
        source: &ZwpPrimarySelectionSourceV1,
        mime: &str,
        pipe: WritePipe,
    ) {
        let bytes = self
            .primary
            .as_ref()
            .filter(|owned| owned.source.inner() == source)
            .and_then(|owned| owned.content.bytes(mime));
        if let Some(bytes) = bytes {
            send_when_writable(&self.loop_handle, pipe, bytes);
        }
    }

    pub(super) fn primary_cancelled(&mut self, source: &ZwpPrimarySelectionSourceV1) {
        if self
            .primary
            .as_ref()
            .is_some_and(|owned| owned.source.inner() == source)
        {
            self.primary = None;
        }
    }
}

/// 键盘只为 serial 而绑：按键、进入时的 serial 是放剪贴板的凭据。keymap 的 fd 随事件丢掉（关掉）。
impl Dispatch<WlKeyboard, WlSeat> for DataDeviceWorker {
    fn event(
        worker: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        seat: &WlSeat,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Enter { serial, .. } | wl_keyboard::Event::Key { serial, .. } =
            event
        {
            worker.note_input(seat, serial);
        }
    }
}

pub(super) type ClipboardSource = OwnedSelection<CopyPasteSource>;
pub(super) type PrimarySource = OwnedSelection<PrimarySelectionSource>;
