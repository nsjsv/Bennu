//! 一个窗口：X 窗口、画布、交画面、帧的节拍、定时、弹出面、读屏适配器。外框由窗口管理器画。

use std::time::{Duration, Instant};

use calloop::RegistrationToken;
use tondo::{Backdrop, Damage, FrameContext, InputEvent, PointerShape, Size, WindowId};
use x11rb::connection::Connection;
use x11rb::errors::ReplyOrIdError;
use x11rb::properties::WmSizeHints;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureNotifyEvent, ConnectionExt as _, CreateGCAux,
    CreateWindowAux, EventMask, Gcontext, Gravity, PropMode, Window as XWindow, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::xcb_ffi::XCBConnection;

use super::client::Client;
use super::output::{Drawable, Output, Sent};
use super::popups::Popups;

/// 窗口要收的事件。
fn events() -> EventMask {
    EventMask::EXPOSURE
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::KEY_PRESS
        | EventMask::KEY_RELEASE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION
        | EventMask::ENTER_WINDOW
        | EventMask::LEAVE_WINDOW
        | EventMask::FOCUS_CHANGE
        | EventMask::PROPERTY_CHANGE
}

/// XDND 协议的版本：别的程序拖东西进来时看窗口上的这个。
const XDND_VERSION: u32 = 5;

/// 窗口管理器拖窗口的方向里「挪」那一个（`_NET_WM_MOVERESIZE`）。
const MOVE: u32 = 8;

pub(crate) struct X11Window {
    pub(crate) id: WindowId,
    pub(crate) xid: XWindow,
    gc: Gcontext,
    spec: tondo::Window,
    pub(crate) output: Output,
    pub(crate) popups: Popups,
    /// 映射了：之前画了也看不见。
    pub(crate) mapped: bool,
    /// 露出来了（服务器不替窗口留画面）：下一帧整窗交。
    exposed: bool,
    /// 交了一帧、服务器还没拷完：这时不画。
    pub(crate) frame_pending: bool,
    /// 最早什么时候画下一帧（上一帧开始画加一次刷新）。
    pub(crate) next_frame: Instant,
    pub(crate) frame_timer: Option<RegistrationToken>,
    /// 按应用要求定好的唤醒时刻。
    pub(crate) wakeup: Option<(Instant, RegistrationToken)>,
    /// 定时器到点了、露出来了：下一次有机会就画一帧，不管应用说要不要。
    pub(crate) woken: bool,
    previous_frame: Duration,
    /// 读屏软件的适配器；读屏软件连着、要过树以后 `access_active`。
    pub(crate) access: accesskit_unix::Adapter,
    pub(crate) access_active: bool,
    /// 已经给这个窗口设的指针形状。
    pub(crate) shown_cursor: Option<PointerShape>,
    /// 已经请窗口管理器模糊后面没有。
    blurred: bool,
}

impl X11Window {
    pub(crate) fn timers(&self) -> impl Iterator<Item = RegistrationToken> + '_ {
        self.wakeup
            .map(|(_, token)| token)
            .into_iter()
            .chain(self.frame_timer)
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        let bounds = self.output.bounds();
        (bounds.width as u32, bounds.height as u32)
    }

    /// 收掉：弹出面、共享内存或者显卡的面、X 窗口。
    pub(crate) fn destroy(self, conn: &XCBConnection) {
        self.popups.destroy(conn);
        self.output.destroy(conn);
        let _ = conn.free_gc(self.gc);
        let _ = conn.destroy_window(self.xid);
    }
}

impl Client {
    fn physical(&self, logical: (u32, u32)) -> (u32, u32) {
        let scale = |value: u32| ((f64::from(value) * self.scale).round() as u32).max(1);
        (scale(logical.0), scale(logical.1))
    }

    pub(crate) fn create_window(&mut self, spec: tondo::Window) -> Result<(), ReplyOrIdError> {
        let conn = &*self.conn;
        let xid = conn.generate_id()?;
        let (width, height) = self.physical(spec.size);
        conn.create_window(
            self.visual.depth,
            xid,
            self.root,
            0,
            0,
            width as u16,
            height as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual.id,
            &CreateWindowAux::new()
                .background_pixmap(x11rb::NONE)
                .border_pixel(0)
                .colormap(self.visual.colormap)
                .bit_gravity(Gravity::NORTH_WEST)
                .event_mask(events()),
        )?;
        let atoms = &self.atoms;
        conn.change_property32(
            PropMode::REPLACE,
            xid,
            atoms.WM_PROTOCOLS,
            AtomEnum::ATOM,
            &[atoms.WM_DELETE_WINDOW],
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            xid,
            atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[atoms._NET_WM_WINDOW_TYPE_NORMAL],
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            xid,
            atoms._NET_WM_PID,
            AtomEnum::CARDINAL,
            &[std::process::id()],
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            xid,
            atoms.XdndAware,
            AtomEnum::ATOM,
            &[XDND_VERSION],
        )?;
        let class = format!("{0}\0{0}\0", self.app_id);
        conn.change_property8(
            PropMode::REPLACE,
            xid,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            class.as_bytes(),
        )?;
        self.set_title(xid, &spec.title)?;
        self.set_min_size(xid, spec.min_size)?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, xid, &CreateGCAux::new().graphics_exposures(0))?;
        conn.map_window(xid)?;
        self.app
            .configure(spec.id, Size { width, height }, self.scale);
        self.ime.create_context(spec.id, xid);
        let mut output = Output::image(self.visual.depth);
        output.resize(width, height);
        self.windows.push(X11Window {
            id: spec.id,
            xid,
            gc,
            access: crate::access::adapter(spec.id, self.access_events.clone()),
            spec,
            output,
            popups: Popups::default(),
            mapped: false,
            exposed: true,
            frame_pending: false,
            next_frame: Instant::now(),
            frame_timer: None,
            wakeup: None,
            woken: true,
            previous_frame: Duration::ZERO,
            access_active: false,
            shown_cursor: None,
            blurred: false,
        });
        Ok(())
    }

    /// 应用改了标题、最小尺寸、窗口底。
    pub(crate) fn update_window(
        &mut self,
        index: usize,
        spec: tondo::Window,
    ) -> Result<(), ReplyOrIdError> {
        let (xid, old) = (self.windows[index].xid, &self.windows[index].spec);
        let (title, min_size) = (spec.title != old.title, spec.min_size != old.min_size);
        if title {
            self.set_title(xid, &spec.title)?;
        }
        if min_size {
            self.set_min_size(xid, spec.min_size)?;
        }
        self.windows[index].spec = spec;
        Ok(())
    }

    fn set_title(&self, xid: XWindow, title: &str) -> Result<(), ReplyOrIdError> {
        let atoms = &self.atoms;
        for property in [atoms._NET_WM_NAME, AtomEnum::WM_NAME.into()] {
            self.conn.change_property8(
                PropMode::REPLACE,
                xid,
                property,
                atoms.UTF8_STRING,
                title.as_bytes(),
            )?;
        }
        Ok(())
    }

    fn set_min_size(&self, xid: XWindow, logical: (u32, u32)) -> Result<(), ReplyOrIdError> {
        let (width, height) = self.physical(logical);
        let mut hints = WmSizeHints::new();
        hints.min_size = Some((width as i32, height as i32));
        hints.set_normal_hints(&*self.conn, xid)?.check()?;
        Ok(())
    }

    /// 窗口管理器摆好、改了窗口的大小。
    pub(crate) fn configured(&mut self, event: ConfigureNotifyEvent) {
        let Some((index, None)) = self.locate(event.window) else {
            return;
        };
        let size = (u32::from(event.width), u32::from(event.height));
        let top = &mut self.windows[index];
        if size != top.size() {
            top.output.resize(size.0, size.1);
            top.exposed = true;
            top.woken = true;
            self.app.configure(
                top.id,
                Size {
                    width: size.0,
                    height: size.1,
                },
                self.scale,
            );
        }
        self.window_moved(index);
    }

    pub(crate) fn mapped(&mut self, xid: XWindow) {
        if let Some((index, None)) = self.locate(xid) {
            let top = &mut self.windows[index];
            top.mapped = true;
            top.woken = true;
        }
    }

    /// 服务器丢了窗口（或弹出面）上的画面：整面重交。
    pub(crate) fn exposed(&mut self, xid: XWindow) {
        match self.locate(xid) {
            Some((index, None)) => {
                let top = &mut self.windows[index];
                top.exposed = true;
                top.woken = true;
            }
            Some((index, Some(popup))) => {
                self.windows[index].popups.expose(popup);
                self.windows[index].woken = true;
            }
            None => {}
        }
    }

    /// 缩放变了：窗口大小（物理像素）不变，按新缩放重排重画。
    pub(crate) fn rescaled(&mut self, index: usize) {
        let top = &mut self.windows[index];
        let (width, height) = top.size();
        top.exposed = true;
        top.woken = true;
        self.app
            .configure(top.id, Size { width, height }, self.scale);
    }

    /// 画一帧：先窗口、再每块弹出面。
    pub(crate) fn draw(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        self.sync_rendering(index)?;
        let top = &mut self.windows[index];
        top.woken = false;
        let started = Instant::now();
        let mut damage = Damage::default();
        let frame = FrameContext {
            now: started,
            previous_frame: top.previous_frame,
        };
        self.app
            .paint(top.id, frame, top.output.canvas(), &mut damage);
        if std::mem::take(&mut top.exposed) {
            damage.add(top.output.bounds());
        }
        self.sync_popups(index)?;
        let top = &mut self.windows[index];
        let drawable = Drawable {
            xid: top.xid,
            gc: top.gc,
            size: top.size(),
            origin: (0, 0),
            translucent: top.spec.backdrop != Backdrop::Opaque,
        };
        let sent = top
            .output
            .present(&self.conn, self.shared_memory, &drawable, &damage)?;
        let waits = self.sent(index, sent);
        let popups_wait = self.present_popups(index)?;
        self.sync_blur(index)?;
        let top = &mut self.windows[index];
        top.frame_pending = waits || popups_wait;
        top.next_frame = started + self.frame_interval;
        if !damage.is_empty() {
            top.previous_frame = started.elapsed();
        }
        Ok(())
    }

    /// 交了以后：要不要等服务器回信。没交出去的下一帧再交；显卡交不了的以后都用 CPU 画。
    pub(crate) fn sent(&mut self, index: usize, sent: Sent) -> bool {
        match sent {
            Sent::Done => false,
            Sent::Waiting => true,
            Sent::Again => {
                self.windows[index].woken = true;
                false
            }
            Sent::Broken(why) => {
                self.gpu.give_up(why);
                self.windows[index].woken = true;
                false
            }
        }
    }

    /// 应用要的画法和窗口现在用的不一样（开关了 GPU、显卡用不了了）：窗口和它的弹出面都换上新的画布，
    /// 应用看到新画布会整面画。
    fn sync_rendering(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        let wanted = self.gpu.wanted(&*self.app);
        let top = &self.windows[index];
        if top.output.uses(wanted.as_ref()) {
            return Ok(());
        }
        let (xid, size) = (top.xid, top.size());
        let mut output = self.output_for(wanted, xid);
        output.resize(size.0, size.1);
        let old = std::mem::replace(&mut self.windows[index].output, output);
        old.destroy(&self.conn);
        self.switch_popups(index);
        Ok(())
    }

    /// 在 X 窗口 `xid` 上用 `wanted`（`None` 是 CPU）画的画布。显卡交不了画面时退回 CPU。
    pub(crate) fn output_for(
        &mut self,
        wanted: Option<std::sync::Arc<tondo_gpu::GpuContext>>,
        xid: XWindow,
    ) -> Output {
        if let Some(context) = wanted {
            match Output::gpu(context, &self.conn, self.screen, xid) {
                Ok(output) => return output,
                Err(error) => self.gpu.give_up(error),
            }
        }
        Output::image(self.visual.depth)
    }

    /// 服务器拷完了某个窗口或弹出面的那一帧。
    pub(crate) fn frame_done(&mut self, drawable: XWindow) {
        if let Some((index, _)) = self.locate(drawable) {
            self.windows[index].frame_pending = false;
        }
    }

    /// 应用要「窗口底模糊」时请窗口管理器模糊后面（支持的窗口管理器认这个属性，空的就是整个窗口）。
    fn sync_blur(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        let top = &mut self.windows[index];
        let wanted = top.spec.backdrop == Backdrop::Blurred;
        if wanted == top.blurred {
            return Ok(());
        }
        top.blurred = wanted;
        let property = self.atoms._KDE_NET_WM_BLUR_BEHIND_REGION;
        match wanted {
            true => self.conn.change_property32(
                PropMode::REPLACE,
                top.xid,
                property,
                AtomEnum::CARDINAL,
                &[],
            )?,
            false => self.conn.delete_property(top.xid, property)?,
        };
        Ok(())
    }

    /// 按住标题栏拖窗口：放开刚才按下时的隐式抓取，交给窗口管理器拖。
    pub(crate) fn begin_move(&mut self, index: usize) {
        let (x, y) = self.last_press;
        let message = ClientMessageEvent::new(
            32,
            self.windows[index].xid,
            self.atoms._NET_WM_MOVERESIZE,
            [x as u32, y as u32, MOVE, 1, 1],
        );
        let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
        let _ = self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            message,
        );
    }

    /// 窗口管理器要关窗口、别的程序拖着东西进来了。
    pub(crate) fn client_message(&mut self, event: ClientMessageEvent) {
        if event.window == self.clipboard.window() {
            self.source_message(event.type_, event.data.as_data32());
            return;
        }
        let Some((index, None)) = self.locate(event.window) else {
            return;
        };
        let window = self.windows[index].id;
        let data = event.data.as_data32();
        if event.type_ == self.atoms.WM_PROTOCOLS && data[0] == self.atoms.WM_DELETE_WINDOW {
            self.dispatch_input(window, InputEvent::CloseRequested);
        } else {
            self.drag_message(window, event.type_, data);
        }
    }
}
