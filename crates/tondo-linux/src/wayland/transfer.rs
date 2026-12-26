//! 剪贴板和拖放：每个座位一个数据设备，剪贴板、拖进来、拖出去都经它（主选区另一个设备，见 `primary`）。
//!
//! - 一个程序在一个座位上只建一个数据设备：有的合成器每个程序只留一个，后建的顶掉先建的。键盘一
//!   出现就建，赶在窗口拿到焦点之前，合成器才会把当前的剪贴板发过来。
//! - 放剪贴板用最近一次输入（按键、按下指针）的序号：合成器只认刚和用户打过交道的程序。
//! - 剪贴板是自己放的（还没被别人顶掉）就直接给自己放的内容，不经合成器绕一圈：复制完马上粘贴时，
//!   合成器可能还没把新的发过来。
//! - 读、写管道都不卡事件循环（拖着字放在自己窗口里时两头都是自己）：读是可读时读一段，写在自己的线程里。

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;

use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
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
    ClipboardWrite, Damage, Drag, DragImage, DragOrigin, DropFailure, InputEvent, Transfer,
    TransferKinds, WindowId, WindowRequests,
};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_source::WlDataSource;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy, QueueHandle};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use super::present::Presenter;
use super::primary::Primary;
use super::window::Client;
use crate::drop_reading::{unread, DropReading, DropStep};
use crate::transfer::{
    decode, encode, first_offered, mimes, offered, own_files, pick, requested, MAX_RECEIVED_BYTES,
};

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

/// 别的程序要的内容写进管道，写完关掉。写出来（几万个文件的地址）、等对方慢慢读都在自己的线程里。
pub(super) fn write_pipe(pipe: WritePipe, write: impl FnOnce() -> Vec<u8> + Send + 'static) {
    let mut pipe = File::from(OwnedFd::from(pipe));
    std::thread::spawn(move || {
        // 对方建管道时可能说了不等：写满了要等它读。
        let sent = fcntl_getfl(&pipe)
            .and_then(|flags| fcntl_setfl(&pipe, flags - OFlags::NONBLOCK))
            .map_err(io::Error::from)
            .and_then(|()| pipe.write_all(&write()));
        if let Err(error) = sent {
            // 对方读够了就关上，不用再给。
            if error.kind() != io::ErrorKind::BrokenPipe {
                eprintln!("剪贴板的内容没给完：{error}");
            }
        }
    });
}

/// 数据设备和正在进行的剪贴板、拖放。
pub(crate) struct Transfers {
    manager: Option<DataDeviceManagerState>,
    device: Option<DataDevice>,
    /// 自己放进剪贴板的（还没被别人顶掉）。
    copied: Option<(CopyPasteSource, Transfer)>,
    /// 正在拖出去的，和跟着指针走的图。
    dragging_out: Option<(DragSource, Transfer, Option<DragIcon>)>,
    /// 拖进来的东西停在哪个窗口上。
    drop_window: Option<WindowId>,
    /// 应用说拖进来的东西能放在现在的位置，要哪几种。
    drop_wanted: Option<TransferKinds>,
    /// 最近一次输入的序号。
    pub(crate) serial: u32,
    /// 主选区（选好的字，中键粘贴）。
    pub(crate) primary: Primary,
}

impl Transfers {
    /// 拖进来的是谁拖的：一个程序同时只拖得了一样东西，自己拖出去的还没完时进来的就是它。
    fn origin(&self) -> DragOrigin {
        match self.dragging_out {
            Some(_) => DragOrigin::ThisApp,
            None => DragOrigin::OtherApp,
        }
    }

    /// 放下的是自己拖着的文件、放的地方收文件时，就是它们。
    fn own_files(&self, wanted: TransferKinds) -> Option<Transfer> {
        let (_, dragged, _) = self.dragging_out.as_ref()?;
        own_files(dragged, wanted)
    }

    pub(crate) fn bind(globals: &GlobalList, queue: &QueueHandle<Client>) -> Self {
        Self {
            manager: DataDeviceManagerState::bind(globals, queue).ok(),
            device: None,
            copied: None,
            dragging_out: None,
            drop_window: None,
            drop_wanted: None,
            serial: 0,
            primary: Primary::bind(globals, queue),
        }
    }

    /// 键盘出现时给它的座位建数据设备（每个程序一个）。
    pub(crate) fn add_seat(&mut self, seat: &WlSeat, queue: &QueueHandle<Client>) {
        if let (Some(manager), None) = (&self.manager, &self.device) {
            self.device = Some(manager.get_data_device(queue, seat));
        }
        self.primary.add_seat(seat, queue);
    }
}

impl Client {
    /// 窗口 `window` 的应用这次要的剪贴板、拖出去的事。
    pub(crate) fn transfer_requests(&mut self, window: WindowId, requests: &mut WindowRequests) {
        if let Some(transfer) = requests.copy.take() {
            self.copy(transfer);
        }
        if let Some(text) = requests.primary.take() {
            self.select_primary(text);
        }
        if let Some(wanted) = requests.paste {
            self.paste(window, wanted);
        }
        if let Some(wanted) = requests.paste_primary {
            self.paste_primary(window, wanted);
        }
        if let Some(wanted) = requests.paste_format {
            self.paste_format(window, wanted);
        }
        if let Some(drag) = requests.drag.take() {
            self.drag_out(window, drag);
        }
    }

    /// 应用自己要放进剪贴板、主选区的。
    pub(crate) fn sync_clipboard_writes(&mut self) {
        for write in self.app.clipboard_writes() {
            match write {
                ClipboardWrite::Clipboard(transfer) => self.copy(transfer),
                ClipboardWrite::Primary(text) => self.select_primary(text),
            }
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

    /// 读剪贴板，读到了交给要的那个窗口。
    fn paste(&mut self, window: WindowId, wanted: TransferKinds) {
        // 自己放进去的也照别人放的那样挑：复制的文件粘进输入框得到的是文字。
        if let Some((_, own)) = &self.transfers.copied {
            let Some(mime) = pick(&mimes(own), wanted) else {
                return;
            };
            let pasted = decode(encode(own, &mime), &mime);
            self.loop_handle
                .insert_idle(move |client| client.deliver(window, InputEvent::Pasted(pasted)));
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
            self.read_pipe(pipe, move |client, read| client.pasted(window, &mime, read));
        }
    }

    /// 要的粘贴读完了：交给要的那个窗口。没读成的不粘：粘进去半截比没粘上更糟。
    pub(super) fn pasted(&mut self, window: WindowId, mime: &str, read: io::Result<Vec<u8>>) {
        match read {
            Ok(bytes) => self.deliver(window, InputEvent::Pasted(decode(bytes, mime))),
            Err(error) => eprintln!("读不了要粘贴的内容（{mime}）：{error}"),
        }
    }

    /// 按格式名读剪贴板，原样的字节交给要的那个窗口；读没读到都回话。
    fn paste_format(&mut self, window: WindowId, wanted: &[&str]) {
        // 自己放进去的不经合成器绕一圈：读自己给的管道会等在自己身上。
        let read = if let Some((_, own)) = &self.transfers.copied {
            let found = first_offered(&mimes(own), wanted).map(|mime| {
                let bytes = encode(own, &mime);
                (mime, bytes)
            });
            Ok(found)
        } else {
            let offer = self
                .transfers
                .device
                .as_ref()
                .and_then(|device| device.data().selection_offer());
            let found = offer.and_then(|offer| {
                let mime = offer.with_mime_types(|offered| first_offered(offered, wanted))?;
                Some((offer, mime))
            });
            match found {
                Some((offer, mime)) => match offer.receive(mime.clone()) {
                    Ok(pipe) => {
                        self.read_pipe(pipe, move |client, read| {
                            let read = read
                                .map(|bytes| Some((mime, bytes)))
                                .map_err(|error| error.to_string());
                            client.deliver(window, InputEvent::ClipboardFormat(read));
                        });
                        return;
                    }
                    Err(error) => Err(error.to_string()),
                },
                None => Ok(None),
            }
        };
        self.loop_handle.insert_idle(move |client| {
            client.deliver(window, InputEvent::ClipboardFormat(read));
        });
    }

    fn drag_out(&mut self, window: WindowId, drag: Drag) {
        let Some(index) = self.index_of(window) else {
            return;
        };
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
        let mut icon = drag
            .image
            .as_ref()
            .and_then(|image| self.drag_icon(index, image));
        let icon_surface = icon.as_ref().map(|icon| icon.surface.wl_surface());
        source.start_drag(device, self.windows[index].surface(), icon_surface, *serial);
        // 开始拖以后它才是拖放图标，这时才交画面。
        if let (Some(icon), Some(image)) = (&mut icon, &drag.image) {
            self.show_drag_icon(index, icon, image);
        }
        self.transfers.dragging_out = Some((source, drag.transfer, icon));
        // 指针归拖放管了，松开不会再交回来。
        self.windows[index].content_grab = false;
    }

    /// 拖着走的图的那块面，按窗口 `index` 的缩放显示。
    fn drag_icon(&self, index: usize, image: &DragImage) -> Option<DragIcon> {
        let scaling = &self.windows[index].scaling;
        let surface: Surface = self.compositor.create_surface(&self.queue).into();
        let factor = scaling.factor();
        let logical = |value: u32| (f64::from(value) / factor).round() as u32;
        let size = (
            logical(image.canvas.width()),
            logical(image.canvas.height()),
        );
        Some(DragIcon {
            viewport: scaling.scale_like_window(surface.wl_surface(), &self.queue, size),
            presenter: Presenter::new(&self.shm).ok()?,
            surface,
        })
    }

    /// 交上拖着走的图，`grip` 那一点对着指针。
    fn show_drag_icon(&self, index: usize, icon: &mut DragIcon, image: &DragImage) {
        let factor = self.windows[index].scaling.factor();
        let logical = |value: i32| (f64::from(value) / factor).round() as i32;
        let bounds = image.canvas.bounds();
        let surface = icon.surface.wl_surface();
        let mut damage = Damage::default();
        damage.add(bounds);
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

    /// 管道可读时读一段，读完（对方关掉）、读不下去、大得收不下时交给 `finish`。
    pub(super) fn read_pipe(
        &mut self,
        pipe: ReadPipe,
        finish: impl FnOnce(&mut Self, io::Result<Vec<u8>>) + 'static,
    ) {
        let mut bytes = Vec::new();
        let mut finish = Some(finish);
        let _ = self
            .loop_handle
            .insert_source(pipe, move |_, file, client| {
                // 直接读进攒着的那份后面，读到多少留多少。
                let start = bytes.len();
                bytes.resize(start + READ_CHUNK, 0);
                let read = (&**file).read(&mut bytes[start..]);
                bytes.truncate(start + *read.as_ref().unwrap_or(&0));
                let done = match read {
                    Ok(0) => Ok(()),
                    Err(error) => Err(error),
                    Ok(_) if bytes.len() > MAX_RECEIVED_BYTES => {
                        Err(io::ErrorKind::FileTooLarge.into())
                    }
                    Ok(_) => return PostAction::Continue,
                };
                if let Some(finish) = finish.take() {
                    let bytes = std::mem::take(&mut bytes);
                    finish(client, done.map(|()| bytes));
                }
                PostAction::Remove
            });
    }

    /// 平台自己生出的输入（粘贴、放下的内容读完了）交给窗口 `window`。
    pub(super) fn deliver(&mut self, window: WindowId, event: InputEvent) {
        self.dispatch_input(window, event);
    }

    /// 拖进来的东西停在窗口 `window` 上的 `(x, y)`（表面上的逻辑坐标）：问应用能不能放，告诉对方。
    fn drag_over(
        &mut self,
        window: WindowId,
        offer: &DragOffer,
        event: impl FnOnce(f64, f64) -> InputEvent,
    ) {
        let Some(index) = self.index_of(window) else {
            return;
        };
        let top = &self.windows[index];
        let factor = top.scaling.factor();
        let margin = f64::from(top.margin);
        let requests = self.dispatch_input(
            window,
            event(offer.x * factor - margin, offer.y * factor - margin),
        );
        self.transfers.drop_wanted = requests.accept_drop;
        let mime = requests
            .accept_drop
            .and_then(|wanted| offer.with_mime_types(|given| DropReading::start(given, wanted)))
            .map(|(_, first)| first);
        let accepted = mime.is_some();
        offer.accept_mime_type(offer.serial, mime);
        // 偏好的动作必须在给的动作里面：放不了时两个都给空，给了「复制」合成器会当协议错误断开连接。
        let (actions, preferred) = if accepted {
            (DndAction::Copy | DndAction::Move, DndAction::Copy)
        } else {
            (DndAction::empty(), DndAction::empty())
        };
        offer.set_actions(actions, preferred);
    }

    fn current_drag(&self) -> Option<DragOffer> {
        self.transfers.device.as_ref()?.data().drag_offer()
    }
}

impl DataDeviceHandler for Client {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        _: f64,
        _: f64,
        surface: &WlSurface,
    ) {
        let Some((index, None)) = self.locate(surface) else {
            return;
        };
        let Some(offer) = self.current_drag() else {
            return;
        };
        let window = self.windows[index].id;
        self.transfers.drop_window = Some(window);
        let kinds = offer.with_mime_types(offered);
        let origin = self.transfers.origin();
        self.drag_over(window, &offer, |x, y| InputEvent::DragEntered {
            x,
            y,
            offered: kinds,
            origin,
        });
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.transfers.drop_wanted = None;
        if let Some(window) = self.transfers.drop_window.take() {
            self.deliver(window, InputEvent::DragLeft);
        }
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {
        if let (Some(offer), Some(window)) = (self.current_drag(), self.transfers.drop_window) {
            self.drag_over(window, &offer, |x, y| InputEvent::DragMoved { x, y });
        }
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let Some(offer) = self.current_drag() else {
            return;
        };
        let Some(window) = self.transfers.drop_window.take() else {
            offer.destroy();
            return;
        };
        let wanted = self.transfers.drop_wanted;
        let (Some(wanted), Some(index)) = (wanted, self.index_of(window)) else {
            offer.destroy();
            return;
        };
        let top = &self.windows[index];
        let factor = top.scaling.factor();
        let margin = f64::from(top.margin);
        let dropped = Dropped {
            window,
            at: (offer.x * factor - margin, offer.y * factor - margin),
            origin: self.transfers.origin(),
            offer,
        };
        if let Some(files) = self.transfers.own_files(wanted) {
            return self.dropped(dropped, Ok(files));
        }
        let given = |given: &[String]| DropReading::start(given, wanted);
        match dropped.offer.with_mime_types(given) {
            Some((reading, mime)) => self.read_dropped(dropped, reading, mime),
            None => dropped.offer.destroy(),
        }
    }
}

/// 放下了的一次拖放。
struct Dropped {
    window: WindowId,
    at: (f64, f64),
    origin: DragOrigin,
    offer: DragOffer,
}

impl Client {
    /// 读放下的东西的 `mime` 这一种，读完照读法接着读下一种或者交给应用。
    fn read_dropped(&mut self, dropped: Dropped, mut reading: DropReading, mime: String) {
        match dropped.offer.receive(mime.clone()) {
            Ok(pipe) => self.read_pipe(pipe, move |client, read| {
                let step = match read {
                    Ok(bytes) => reading.accept(&mime, bytes),
                    Err(error) => DropStep::Finished(Err(unread(error))),
                };
                match step {
                    DropStep::Read(next) => client.read_dropped(dropped, reading, next),
                    DropStep::Finished(transfer) => client.dropped(dropped, transfer),
                }
            }),
            Err(error) => {
                let failed = DropFailure::Unreadable(error.to_string());
                self.dropped(dropped, Err(failed));
            }
        }
    }

    /// 放下的东西读完了。读成了才告诉对方完事：对方这时才删掉移动过来的原件。
    fn dropped(&mut self, dropped: Dropped, transfer: Result<Transfer, DropFailure>) {
        let Dropped {
            window,
            at: (x, y),
            origin,
            offer,
        } = dropped;
        if transfer.is_ok() {
            offer.finish();
        }
        offer.destroy();
        self.deliver(
            window,
            InputEvent::Dropped {
                x,
                y,
                transfer,
                origin,
            },
        );
    }
}

impl DataOfferHandler for Client {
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

impl DataSourceHandler for Client {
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
        let write = copied
            .into_iter()
            .chain(dragged)
            .find(|(inner, _)| *inner == source)
            .and_then(|(_, transfer)| requested(transfer, mime));
        if let Some(write) = write {
            write_pipe(pipe, write);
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

delegate_data_device!(Client);
