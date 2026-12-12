//! 剪贴板和拖放：每个座位一个数据设备，剪贴板、拖进来、拖出去都经它。
//!
//! - 一个程序在一个座位上只建一个数据设备：有的合成器每个程序只留一个，后建的顶掉先建的。键盘一
//!   出现就建，赶在窗口拿到焦点之前，合成器才会把当前的剪贴板发过来。
//! - 放剪贴板用最近一次输入（按键、按下指针）的序号：合成器只认刚和用户打过交道的程序。
//! - 剪贴板是自己放的（还没被别人顶掉）就直接给自己放的内容，不经合成器绕一圈：复制完马上粘贴时，
//!   合成器可能还没把新的发过来。
//! - 读、写管道都是可读、可写时做一段，不卡事件循环：拖到自己窗口里时，两头都在这个线程上。

use std::io::{Read, Write};

use smithay_client_toolkit::compositor::Surface;
use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use smithay_client_toolkit::data_device_manager::data_source::{
    CopyPasteSource, DataSourceHandler, DragSource,
};
use smithay_client_toolkit::data_device_manager::{DataDeviceManagerState, ReadPipe, WritePipe};
use smithay_client_toolkit::delegate_data_device;
use smithay_client_toolkit::reexports::calloop::PostAction;
use tondo::{
    Backdrop, Damage, Drag, DragImage, InputEvent, Transfer, TransferKinds, WindowRequests,
};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_source::WlDataSource;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy, QueueHandle};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use crate::present::Presenter;

use crate::window::WindowState;

/// 文字的几种叫法，按我们给出、想要的先后。
const TEXT_MIMES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];
const FILES_MIME: &str = "text/uri-list";
/// 图片有好几种格式时先挑它：截图、浏览器复制的图都给。
const PNG_MIME: &str = "image/png";
/// 写管道一次最多写这么多：管道可写时至少空着这么多，一次写完不会卡住。
const PIPE_CHUNK: usize = 4096;
/// 读管道一次最多读这么多（有多少读多少，不会等）：图片有好几兆，一次读一页要醒上千次。
const READ_CHUNK: usize = 64 * 1024;

/// 拖出去时跟着指针走的图，拖完跟着收掉。
struct DragIcon {
    surface: Surface,
    viewport: Option<WpViewport>,
    presenter: Presenter,
}

impl Drop for DragIcon {
    fn drop(&mut self) {
        if let Some(viewport) = &self.viewport {
            viewport.destroy();
        }
    }
}

/// 数据设备和正在进行的剪贴板、拖放。
pub(crate) struct Transfers {
    manager: Option<DataDeviceManagerState>,
    device: Option<DataDevice>,
    /// 自己放进剪贴板的（还没被别人顶掉）。
    copied: Option<(CopyPasteSource, Transfer)>,
    /// 正在拖出去的，和跟着指针走的图。
    dragging_out: Option<(DragSource, Transfer, Option<DragIcon>)>,
    /// 应用说拖进来的东西能放在现在的位置，要哪几种。
    drop_wanted: Option<TransferKinds>,
    /// 最近一次输入的序号。
    pub(crate) serial: u32,
}

impl Transfers {
    pub(crate) fn bind(globals: &GlobalList, queue: &QueueHandle<WindowState>) -> Self {
        Self {
            manager: DataDeviceManagerState::bind(globals, queue).ok(),
            device: None,
            copied: None,
            dragging_out: None,
            drop_wanted: None,
            serial: 0,
        }
    }

    /// 键盘出现时给它的座位建数据设备（每个程序一个）。
    pub(crate) fn add_seat(&mut self, seat: &WlSeat, queue: &QueueHandle<WindowState>) {
        if let (Some(manager), None) = (&self.manager, &self.device) {
            self.device = Some(manager.get_data_device(queue, seat));
        }
    }
}

/// 一份东西按某种叫法写成的字节。
fn encode(transfer: &Transfer, mime: &str) -> Vec<u8> {
    match (transfer, mime) {
        (Transfer::Files(files), FILES_MIME) => files
            .iter()
            .map(|file| format!("{file}\r\n"))
            .collect::<String>()
            .into_bytes(),
        (Transfer::Files(files), _) => files.join("\n").into_bytes(),
        (Transfer::Text(text), _) => text.clone().into_bytes(),
        (Transfer::Image { bytes, .. }, _) => bytes.clone(),
    }
}

fn mimes(transfer: &Transfer) -> Vec<String> {
    match transfer {
        Transfer::Text(_) => TEXT_MIMES.map(str::to_owned).to_vec(),
        Transfer::Files(_) => std::iter::once(FILES_MIME)
            .chain(TEXT_MIMES)
            .map(str::to_owned)
            .collect(),
        Transfer::Image { mime, .. } => vec![mime.clone()],
    }
}

/// 对方给的东西里挑一种读：要的里面按文件、图片、文字的先后挑；图片先挑 PNG。
fn pick(offered: &[String], wanted: TransferKinds) -> Option<String> {
    let has = |mime: &str| offered.iter().any(|offer| offer == mime);
    if wanted.files && has(FILES_MIME) {
        return Some(FILES_MIME.to_owned());
    }
    if wanted.image {
        let image = if has(PNG_MIME) {
            Some(PNG_MIME)
        } else {
            offered
                .iter()
                .map(String::as_str)
                .find(|mime| is_image(mime))
        };
        if let Some(image) = image {
            return Some(image.to_owned());
        }
    }
    TEXT_MIMES
        .into_iter()
        .filter(|_| wanted.text)
        .find(|mime| has(mime))
        .map(str::to_owned)
}

fn is_image(mime: &str) -> bool {
    mime.starts_with("image/")
}

fn offered(mimes: &[String]) -> TransferKinds {
    TransferKinds {
        text: mimes.iter().any(|mime| TEXT_MIMES.contains(&mime.as_str())),
        files: mimes.iter().any(|mime| mime == FILES_MIME),
        image: mimes.iter().any(|mime| is_image(mime)),
    }
}

fn decode(bytes: Vec<u8>, mime: &str) -> Transfer {
    if is_image(mime) {
        return Transfer::Image {
            mime: mime.to_owned(),
            bytes,
        };
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if mime == FILES_MIME {
        // uri-list：一行一个，`#` 开头的是注释。
        let files = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned)
            .collect();
        Transfer::Files(files)
    } else {
        Transfer::Text(text)
    }
}

impl WindowState {
    /// 应用这次要的剪贴板、拖出去的事。
    pub(crate) fn transfer_requests(&mut self, requests: &mut WindowRequests) {
        if let Some(transfer) = requests.copy.take() {
            self.copy(transfer);
        }
        if let Some(wanted) = requests.paste {
            self.paste(wanted);
        }
        if let Some(drag) = requests.drag.take() {
            self.drag_out(drag);
        }
    }

    fn copy(&mut self, transfer: Transfer) {
        let (Some(manager), Some(device)) = (&self.transfers.manager, &self.transfers.device)
        else {
            return;
        };
        let source = manager.create_copy_paste_source(&self.queue, mimes(&transfer));
        source.set_selection(device, self.transfers.serial);
        self.transfers.copied = Some((source, transfer));
    }

    fn paste(&mut self, wanted: TransferKinds) {
        // 自己放进去的也照别人放的那样挑：复制的文件粘进输入框得到的是文字。
        if let Some((_, own)) = &self.transfers.copied {
            let Some(mime) = pick(&mimes(own), wanted) else {
                return;
            };
            let pasted = decode(encode(own, &mime), &mime);
            self.loop_handle
                .insert_idle(move |state| state.deliver(InputEvent::Pasted(pasted)));
            return;
        }
        let Some(offer) = self
            .transfers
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
            self.read_pipe(pipe, move |bytes| InputEvent::Pasted(decode(bytes, &mime)));
        }
    }

    fn drag_out(&mut self, drag: Drag) {
        let (Some(manager), Some(device), Some((_, serial))) = (
            &self.transfers.manager,
            &self.transfers.device,
            &self.last_press,
        ) else {
            return;
        };
        let source = manager.create_drag_and_drop_source(
            &self.queue,
            mimes(&drag.transfer),
            DndAction::Copy | DndAction::Move,
        );
        let mut icon = drag.image.as_ref().and_then(|image| self.drag_icon(image));
        let icon_surface = icon.as_ref().map(|icon| icon.surface.wl_surface());
        source.start_drag(device, self.surface(), icon_surface, *serial);
        // 开始拖以后它才是拖放图标，这时才交画面。
        if let (Some(icon), Some(image)) = (&mut icon, &drag.image) {
            self.show_drag_icon(icon, image);
        }
        self.transfers.dragging_out = Some((source, drag.transfer, icon));
        // 指针归拖放管了，松开不会再交回来。
        self.content_grab = false;
    }

    /// 拖着走的图的那块面，按窗口的缩放显示。
    fn drag_icon(&self, image: &DragImage) -> Option<DragIcon> {
        let surface: Surface = self.compositor.create_surface(&self.queue).into();
        let factor = self.scaling.factor();
        let logical = |value: u32| (f64::from(value) / factor).round() as u32;
        let size = (
            logical(image.canvas.width()),
            logical(image.canvas.height()),
        );
        Some(DragIcon {
            viewport: self
                .scaling
                .scale_like_window(surface.wl_surface(), &self.queue, size),
            presenter: Presenter::new(&self.shm).ok()?,
            surface,
        })
    }

    /// 交上拖着走的图，`grip` 那一点对着指针。
    fn show_drag_icon(&self, icon: &mut DragIcon, image: &DragImage) {
        let factor = self.scaling.factor();
        let logical = |value: i32| (f64::from(value) / factor).round() as i32;
        let bounds = image.canvas.bounds();
        let surface = icon.surface.wl_surface();
        let mut damage = Damage::default();
        damage.add(bounds);
        icon.presenter
            .prepare(Backdrop::Translucent, self.shm.formats(), bounds);
        if icon
            .presenter
            .present(&image.canvas, &damage, surface, None)
            .is_err()
        {
            return;
        }
        // 挪图要 wl_surface 第 5 版；更老的合成器上图的左上角对着指针。
        if surface.version() >= 5 {
            surface.offset(-logical(image.grip.0), -logical(image.grip.1));
        }
        surface.commit();
    }

    /// 管道可读时读一段，读完（对方关掉）把内容换成输入交给应用。
    fn read_pipe(&mut self, pipe: ReadPipe, finish: impl FnOnce(Vec<u8>) -> InputEvent + 'static) {
        let mut bytes = Vec::new();
        let mut finish = Some(finish);
        let _ = self.loop_handle.insert_source(pipe, move |_, file, state| {
            // 直接读进攒着的那份后面，读到多少留多少。
            let start = bytes.len();
            bytes.resize(start + READ_CHUNK, 0);
            let read = (&**file).read(&mut bytes[start..]);
            bytes.truncate(start + *read.as_ref().unwrap_or(&0));
            match read {
                Ok(0) | Err(_) => {
                    if let Some(finish) = finish.take() {
                        state.deliver(finish(std::mem::take(&mut bytes)));
                    }
                    PostAction::Remove
                }
                Ok(_) => PostAction::Continue,
            }
        });
    }

    /// 管道可写时写一段，写完关掉。
    fn write_pipe(&mut self, pipe: WritePipe, bytes: Vec<u8>) {
        let mut written = 0;
        let _ = self.loop_handle.insert_source(pipe, move |_, file, _| {
            let end = (written + PIPE_CHUNK).min(bytes.len());
            match (&**file).write(&bytes[written..end]) {
                Ok(count) if written + count < bytes.len() => {
                    written += count;
                    PostAction::Continue
                }
                _ => PostAction::Remove,
            }
        });
    }

    /// 平台自己生出的输入（粘贴、放下的内容读完了）交给应用。
    fn deliver(&mut self, event: InputEvent) {
        self.dispatch_input(event);
        self.after_input();
    }

    /// 拖进来的东西停在 `(x, y)`（表面上的逻辑坐标）：问应用能不能放，告诉对方。
    fn drag_over(&mut self, offer: &DragOffer, event: impl FnOnce(f64, f64) -> InputEvent) {
        let factor = self.scaling.factor();
        let margin = f64::from(self.margin);
        let requests =
            self.dispatch_input(event(offer.x * factor - margin, offer.y * factor - margin));
        self.transfers.drop_wanted = requests.accept_drop;
        let mime = requests
            .accept_drop
            .and_then(|wanted| offer.with_mime_types(|offered| pick(offered, wanted)));
        let accepted = mime.is_some();
        offer.accept_mime_type(offer.serial, mime);
        // 偏好的动作必须在给的动作里面：放不了时两个都给空，给了「复制」合成器会当协议错误断开连接。
        let (actions, preferred) = if accepted {
            (DndAction::Copy | DndAction::Move, DndAction::Copy)
        } else {
            (DndAction::empty(), DndAction::empty())
        };
        offer.set_actions(actions, preferred);
        self.after_input();
    }

    fn current_drag(&self) -> Option<DragOffer> {
        self.transfers.device.as_ref()?.data().drag_offer()
    }
}

impl DataDeviceHandler for WindowState {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        _: f64,
        _: f64,
        surface: &WlSurface,
    ) {
        let Some(offer) = self.current_drag().filter(|_| surface == self.surface()) else {
            return;
        };
        let kinds = offer.with_mime_types(offered);
        self.drag_over(&offer, |x, y| InputEvent::DragEntered {
            x,
            y,
            offered: kinds,
        });
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.transfers.drop_wanted = None;
        self.deliver(InputEvent::DragLeft);
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {
        if let Some(offer) = self.current_drag() {
            self.drag_over(&offer, |x, y| InputEvent::DragMoved { x, y });
        }
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let Some(offer) = self.current_drag() else {
            return;
        };
        let Some(mime) = self
            .transfers
            .drop_wanted
            .and_then(|wanted| offer.with_mime_types(|offered| pick(offered, wanted)))
        else {
            offer.destroy();
            return;
        };
        let factor = self.scaling.factor();
        let margin = f64::from(self.margin);
        let (x, y) = (offer.x * factor - margin, offer.y * factor - margin);
        match offer.receive(mime.clone()) {
            Ok(pipe) => {
                self.read_pipe(pipe, move |bytes| {
                    // 读完才算接住了：这时告诉对方完事，它才删掉移动过来的原件。
                    offer.finish();
                    offer.destroy();
                    InputEvent::Dropped {
                        x,
                        y,
                        transfer: decode(bytes, &mime),
                    }
                });
            }
            Err(_) => offer.destroy(),
        }
    }
}

impl DataOfferHandler for WindowState {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for WindowState {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        pipe: WritePipe,
    ) {
        let copied = self
            .transfers
            .copied
            .as_ref()
            .map(|(copied, transfer)| (copied.inner(), transfer));
        let dragged = self
            .transfers
            .dragging_out
            .as_ref()
            .map(|(dragged, transfer, _)| (dragged.inner(), transfer));
        let bytes = copied
            .into_iter()
            .chain(dragged)
            .find(|(inner, _)| *inner == source)
            .map(|(_, transfer)| encode(transfer, &mime));
        if let Some(bytes) = bytes {
            self.write_pipe(pipe, bytes);
        }
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self
            .transfers
            .copied
            .as_ref()
            .is_some_and(|(copied, _)| copied.inner() == source)
        {
            self.transfers.copied = None;
        }
        if self
            .transfers
            .dragging_out
            .as_ref()
            .is_some_and(|(dragged, _, _)| dragged.inner() == source)
        {
            self.transfers.dragging_out = None;
        }
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self
            .transfers
            .dragging_out
            .as_ref()
            .is_some_and(|(dragged, _, _)| dragged.inner() == source)
        {
            self.transfers.dragging_out = None;
        }
    }

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

delegate_data_device!(WindowState);

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(mimes: &[&str]) -> Vec<String> {
        mimes.iter().map(|mime| (*mime).to_owned()).collect()
    }

    const TEXT: TransferKinds = TransferKinds {
        text: true,
        files: false,
        image: false,
    };
    const ANYTHING: TransferKinds = TransferKinds {
        text: true,
        files: true,
        image: true,
    };

    #[test]
    fn the_receiver_gets_the_first_kind_it_wants_in_files_image_text_order() {
        let copied_image = offer(&["text/html", "image/jpeg", "image/png", "UTF8_STRING"]);
        assert_eq!(pick(&copied_image, ANYTHING).as_deref(), Some("image/png"));
        assert_eq!(pick(&copied_image, TEXT).as_deref(), Some("UTF8_STRING"));
        let jpeg_only = offer(&["image/jpeg"]);
        assert_eq!(pick(&jpeg_only, ANYTHING).as_deref(), Some("image/jpeg"));
        assert_eq!(pick(&jpeg_only, TEXT), None);
        let files = offer(&["text/plain", FILES_MIME, "image/png"]);
        assert_eq!(pick(&files, ANYTHING).as_deref(), Some(FILES_MIME));
    }

    #[test]
    fn images_pass_through_unchanged() {
        let image = Transfer::Image {
            mime: "image/png".into(),
            bytes: vec![0x89, b'P', b'N', b'G'],
        };
        assert_eq!(mimes(&image), ["image/png"]);
        assert_eq!(decode(encode(&image, "image/png"), "image/png"), image);
        let kinds = offered(&offer(&["image/webp", "text/plain"]));
        assert!(kinds.image && kinds.text && !kinds.files);
    }
}
