//! 拖放（XDND 第 5 版）。拖进来：别的程序发进入、位置、离开、放下的消息，我们问应用能不能放、回状态，放下了
//! 按剪贴板那样读数据（[`super::clipboard`]），读完回「完事」。拖出去：占住 `XdndSelection`、抓住指针，指针
//! 挪动时找它底下认 XDND 的窗口给它发消息，松开时发放下；跟着指针的图不接输入，找窗口时穿过它。

use tondo::{
    Drag, DragImage, DragOrigin, DropFailure, InputEvent, Transfer, TransferKinds, WindowId,
};
use x11rb::connection::Connection;
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ButtonPressEvent, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _,
    CreateGCAux, CreateWindowAux, EventMask, Gcontext, GrabMode, MotionNotifyEvent, PropMode,
    Window as XWindow, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;

use super::client::Client;
use super::clipboard::{Purpose, Stage};
use super::present::Image;
use crate::drop_reading::{DropReading, DropStep};
use crate::transfer::{mimes, offered, own_files};

const XDND_VERSION: u32 = 5;

#[derive(Default)]
pub(crate) struct Dnd {
    incoming: Option<Incoming>,
    outgoing: Option<Outgoing>,
}

/// 拖进来的：给了哪几种格式、停在我们哪个窗口的哪、应用说能放的话要哪几种（拖的那边每条消息都带着）。
struct Incoming {
    given: Vec<String>,
    window: Option<WindowId>,
    at: (f64, f64),
    wanted: Option<TransferKinds>,
}

/// 放下了的一次拖放。
pub(crate) struct Dropped {
    window: WindowId,
    at: (f64, f64),
    source: XWindow,
    origin: DragOrigin,
}

/// 拖出去的：东西、现在停在谁上面（它认的 XDND 版本）、对方说能不能放、跟着指针的图。
struct Outgoing {
    transfer: Transfer,
    target: Option<XWindow>,
    accepted: bool,
    icon: Option<DragIcon>,
}

struct DragIcon {
    xid: XWindow,
    gc: Gcontext,
    image: Image,
    grip: (i32, i32),
}

impl Dnd {
    /// 拖进来的是谁拖的：一个程序同时只拖得了一样东西，自己拖出去的还没完时进来的就是它。
    fn origin(&self) -> DragOrigin {
        match self.outgoing {
            Some(_) => DragOrigin::ThisApp,
            None => DragOrigin::OtherApp,
        }
    }

    /// 正在拖出去的（别人放下时来要）。
    pub(crate) fn dragged(&self) -> Option<Transfer> {
        self.outgoing
            .as_ref()
            .map(|outgoing| outgoing.transfer.clone())
    }
}

impl Client {
    fn send_message(&self, to: XWindow, type_: Atom, data: [u32; 5]) {
        let message = ClientMessageEvent::new(32, to, type_, data);
        let _ = self
            .conn
            .send_event(false, to, EventMask::NO_EVENT, message);
    }

    /// 别的程序拖着东西进了、在窗口 `window` 上挪、离开、放下。
    pub(crate) fn drag_message(&mut self, window: WindowId, type_: Atom, data: [u32; 5]) {
        let atoms = self.atoms;
        let source = data[0];
        if type_ == atoms.XdndEnter {
            let listed: Vec<Atom> = match data[1] & 1 {
                1 => self
                    .conn
                    .get_property(false, source, atoms.XdndTypeList, AtomEnum::ATOM, 0, 1024)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok())
                    .and_then(|reply| reply.value32().map(Iterator::collect))
                    .unwrap_or_default(),
                _ => data[2..5]
                    .iter()
                    .copied()
                    .filter(|atom| *atom != 0)
                    .collect(),
            };
            let given = listed
                .into_iter()
                .filter_map(|atom| self.clipboard.name(&self.conn, atom).ok())
                .collect();
            self.dnd.incoming = Some(Incoming {
                given,
                window: None,
                at: (0.0, 0.0),
                wanted: None,
            });
        } else if type_ == atoms.XdndPosition {
            self.drag_position(window, source, data);
        } else if type_ == atoms.XdndLeave {
            self.dnd.incoming = None;
            self.dispatch_input(window, InputEvent::DragLeft);
        } else if type_ == atoms.XdndDrop {
            self.last_time = data[2];
            let incoming = self.dnd.incoming.take();
            let landed = incoming.and_then(|incoming| {
                let dropped = Dropped {
                    window,
                    at: incoming.at,
                    source,
                    origin: self.dnd.origin(),
                };
                Some((dropped, incoming.given, incoming.wanted?))
            });
            let Some((dropped, given, wanted)) = landed else {
                return self.not_taken(window, source);
            };
            let dragged = self.dnd.outgoing.as_ref();
            if let Some(files) = dragged.and_then(|drag| own_files(&drag.transfer, wanted)) {
                return self.dropped(dropped, Ok(files));
            }
            match DropReading::start(&given, wanted) {
                Some((reading, mime)) => self.read_dropped(dropped, reading, mime),
                None => self.not_taken(window, source),
            }
        }
    }

    /// 放在了不收它的地方。
    fn not_taken(&mut self, window: WindowId, source: XWindow) {
        self.dispatch_input(window, InputEvent::DragLeft);
        self.drop_finished(window, source, false);
    }

    /// 读放下的东西的 `mime` 这一种。
    fn read_dropped(&mut self, dropped: Dropped, reading: DropReading, mime: String) {
        let selection = self.atoms.XdndSelection;
        self.start_read(
            selection,
            selection,
            Purpose::Drop(dropped, reading),
            Stage::Data(mime),
        );
    }

    /// 放下的东西读到了 `mime` 这一种：照读法接着读下一种，或者交给应用。
    pub(crate) fn dropped_format_read(
        &mut self,
        dropped: Dropped,
        mut reading: DropReading,
        mime: &str,
        read: Result<Vec<u8>, DropFailure>,
    ) {
        let step = match read {
            Ok(bytes) => reading.accept(mime, bytes),
            Err(failed) => DropStep::Finished(Err(failed)),
        };
        match step {
            DropStep::Read(next) => self.read_dropped(dropped, reading, next),
            DropStep::Finished(transfer) => self.dropped(dropped, transfer),
        }
    }

    /// 放下的东西交给应用，再告诉拖的那边完事了。
    fn dropped(&mut self, dropped: Dropped, transfer: Result<Transfer, DropFailure>) {
        let Dropped {
            window,
            at: (x, y),
            source,
            origin,
        } = dropped;
        let taken = transfer.is_ok();
        self.dispatch_input(
            window,
            InputEvent::Dropped {
                x,
                y,
                transfer,
                origin,
            },
        );
        self.drop_finished(window, source, taken);
    }

    /// 拖着的停在屏幕上的这一点：换成窗口里的，问应用能不能放，回给拖的那边。
    fn drag_position(&mut self, window: WindowId, source: XWindow, data: [u32; 5]) {
        let Some(index) = self.index_of(window) else {
            return;
        };
        let (root_x, root_y) = ((data[2] >> 16) as i16, (data[2] & 0xffff) as i16);
        let Some(point) = self
            .conn
            .translate_coordinates(self.root, self.windows[index].xid, root_x, root_y)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            return;
        };
        // 换成内容的坐标：内容在外框里面。
        let margin = f64::from(self.windows[index].frame.margin);
        let (x, y) = (
            f64::from(point.dst_x) - margin,
            f64::from(point.dst_y) - margin,
        );
        let origin = self.dnd.origin();
        let Some(incoming) = &mut self.dnd.incoming else {
            return;
        };
        let entered = incoming.window.replace(window).is_none();
        incoming.at = (x, y);
        let event = match entered {
            true => InputEvent::DragEntered {
                x,
                y,
                offered: offered(&incoming.given),
                origin,
            },
            false => InputEvent::DragMoved { x, y },
        };
        let requests = self.dispatch_input(window, event);
        if let Some(incoming) = &mut self.dnd.incoming {
            incoming.wanted = requests.accept_drop;
        }
        let accepted = requests.accept_drop.is_some();
        let action = if accepted {
            self.atoms.XdndActionCopy
        } else {
            0
        };
        // 第 2 位：指针在窗口里挪就接着发位置来（不给一块「这里面都一样」的区域）。
        let flags = u32::from(accepted) | 2;
        self.send_message(
            source,
            self.atoms.XdndStatus,
            [self.windows[index].xid, flags, 0, 0, action],
        );
    }

    /// 告诉拖的那边完事了，东西收没收下。
    fn drop_finished(&mut self, window: WindowId, source: XWindow, accepted: bool) {
        let Some(index) = self.index_of(window) else {
            return;
        };
        let action = if accepted {
            self.atoms.XdndActionCopy
        } else {
            0
        };
        self.send_message(
            source,
            self.atoms.XdndFinished,
            [self.windows[index].xid, u32::from(accepted), action, 0, 0],
        );
    }

    /// 应用要把东西拖出去（按着指针时）：占住选区、抓住指针、跟着指针的图。
    pub(crate) fn drag_out(&mut self, window: WindowId, drag: Drag) {
        let Some(index) = self.index_of(window) else {
            return;
        };
        let source = self.clipboard.window();
        let _ = self
            .conn
            .set_selection_owner(source, self.atoms.XdndSelection, self.last_time);
        let types: Vec<Atom> = mimes(&drag.transfer)
            .iter()
            .filter_map(|mime| self.clipboard.atom(&self.conn, mime).ok())
            .collect();
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            source,
            self.atoms.XdndTypeList,
            AtomEnum::ATOM,
            &types,
        );
        let mask = EventMask::POINTER_MOTION | EventMask::BUTTON_RELEASE;
        drop(self.conn.grab_pointer(
            false,
            self.windows[index].xid,
            mask,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            x11rb::NONE,
            self.last_time,
        ));
        let icon = drag
            .image
            .as_ref()
            .and_then(|image| self.drag_icon(image).ok());
        self.dnd.outgoing = Some(Outgoing {
            transfer: drag.transfer,
            target: None,
            accepted: false,
            icon,
        });
    }

    /// 跟着指针走的图：不归窗口管理器管、不接输入（找指针底下的窗口时穿过它）。
    fn drag_icon(&self, image: &DragImage) -> Result<DragIcon, ReplyOrIdError> {
        let conn = &*self.conn;
        let xid = conn.generate_id()?;
        let (width, height) = (image.canvas.width(), image.canvas.height());
        conn.create_window(
            self.visual.depth,
            xid,
            self.root,
            0,
            0,
            width.max(1) as u16,
            height.max(1) as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual.id,
            &CreateWindowAux::new()
                .background_pixmap(x11rb::NONE)
                .border_pixel(0)
                .colormap(self.visual.colormap)
                .override_redirect(1),
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            xid,
            self.atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[self.atoms._NET_WM_WINDOW_TYPE_DND],
        )?;
        conn.shape_rectangles(
            shape::SO::SET,
            shape::SK::INPUT,
            x11rb::protocol::xproto::ClipOrdering::UNSORTED,
            xid,
            0,
            0,
            &[],
        )?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, xid, &CreateGCAux::new().graphics_exposures(0))?;
        conn.map_window(xid)?;
        let mut icon = DragIcon {
            xid,
            gc,
            image: Image::new(self.visual.depth),
            grip: image.grip,
        };
        let mut damage = tondo::Damage::default();
        damage.add(image.canvas.bounds());
        icon.image.present(
            conn,
            self.shared_memory,
            (xid, gc),
            &image.canvas,
            &damage,
            (0, 0),
        )?;
        Ok(icon)
    }

    /// 拖出去时指针挪了：图跟着，底下换了窗口就离开旧的、进入新的，再报位置。返回是不是在拖。
    pub(crate) fn drag_moved(&mut self, event: &MotionNotifyEvent) -> bool {
        let Some(outgoing) = &self.dnd.outgoing else {
            return false;
        };
        let (x, y) = (event.root_x, event.root_y);
        if let Some(icon) = &outgoing.icon {
            let aux = ConfigureWindowAux::new()
                .x(i32::from(x) - icon.grip.0)
                .y(i32::from(y) - icon.grip.1);
            let _ = self.conn.configure_window(icon.xid, &aux);
        }
        let target = self.xdnd_window_at(x, y);
        let source = self.clipboard.window();
        let atoms = self.atoms;
        let previous = outgoing.target;
        if target != previous {
            if let Some(previous) = previous {
                self.send_message(previous, atoms.XdndLeave, [source, 0, 0, 0, 0]);
            }
            if let Some(target) = target {
                // 第 0 位：格式在 XdndTypeList 里。
                self.send_message(
                    target,
                    atoms.XdndEnter,
                    [source, (XDND_VERSION << 24) | 1, 0, 0, 0],
                );
            }
            if let Some(outgoing) = &mut self.dnd.outgoing {
                outgoing.target = target;
                outgoing.accepted = false;
            }
        }
        if let Some(target) = target {
            let position = (u32::from(x as u16) << 16) | u32::from(y as u16);
            self.send_message(
                target,
                atoms.XdndPosition,
                [source, 0, position, event.time, atoms.XdndActionCopy],
            );
        }
        true
    }

    /// 屏幕上这一点底下认 XDND 的顶层窗口：从根窗口一层层往下找。
    fn xdnd_window_at(&self, x: i16, y: i16) -> Option<XWindow> {
        let mut window = self.root;
        loop {
            let child = self
                .conn
                .translate_coordinates(self.root, window, x, y)
                .ok()?
                .reply()
                .ok()?
                .child;
            if child == x11rb::NONE {
                return None;
            }
            let aware = self
                .conn
                .get_property(false, child, self.atoms.XdndAware, AtomEnum::ATOM, 0, 1)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .is_some_and(|reply| reply.value_len > 0);
            if aware {
                return Some(child);
            }
            window = child;
        }
    }

    /// 拖出去时松开：对方说能放就放下，不然离开。返回是不是在拖。
    pub(crate) fn drag_released(&mut self, event: &ButtonPressEvent) -> bool {
        let Some(outgoing) = self.dnd.outgoing.take() else {
            return false;
        };
        let _ = self.conn.ungrab_pointer(event.time);
        if let Some(icon) = outgoing.icon {
            icon.image.destroy(&self.conn);
            let _ = self.conn.free_gc(icon.gc);
            let _ = self.conn.destroy_window(icon.xid);
        }
        let source = self.clipboard.window();
        if let Some(target) = outgoing.target {
            match outgoing.accepted {
                true => {
                    self.send_message(target, self.atoms.XdndDrop, [source, 0, event.time, 0, 0]);
                    // 对方读完以前还要能答它要的数据：留着东西，等它回「完事」。
                    self.dnd.outgoing = Some(Outgoing {
                        transfer: outgoing.transfer,
                        target: Some(target),
                        accepted: true,
                        icon: None,
                    });
                }
                false => self.send_message(target, self.atoms.XdndLeave, [source, 0, 0, 0, 0]),
            }
        }
        true
    }

    /// 发到拖出去那边（选区窗口）的回信：对方能不能放、放完了。
    pub(crate) fn source_message(&mut self, type_: Atom, data: [u32; 5]) {
        let Some(outgoing) = &mut self.dnd.outgoing else {
            return;
        };
        if type_ == self.atoms.XdndStatus && outgoing.target == Some(data[0]) {
            outgoing.accepted = data[1] & 1 == 1;
        } else if type_ == self.atoms.XdndFinished {
            self.dnd.outgoing = None;
        }
    }
}
