//! 一个窗口：X 窗口、画布、交画面、帧的节拍、定时、弹出面、读屏适配器。外框自己画（见 `frame`）：X 窗口比
//! 内容大一圈，画布只有内容那么大。

use std::time::{Duration, Instant};

use calloop::RegistrationToken;
use tondo::{
    Activation, Backdrop, Damage, FrameContext, InputEvent, Parent, PointerShape, Rendering,
    Resize, Size, WindowId, WindowState,
};
use x11rb::connection::Connection;
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureNotifyEvent, ConnectionExt as _, CreateGCAux,
    CreateWindowAux, EventMask, Gcontext, Gravity, PropMode, Window as XWindow, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;
use x11rb::xcb_ffi::XCBConnection;

use super::client::Client;
use super::frame::WindowFrame;
use super::output::{Drawable, Output, Sent};
use super::popups::Popups;
use crate::motion::{self, Motion};
use crate::parent::{modal_blockers, own_parent};
use crate::wakeup::Armed;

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

pub(crate) struct X11Window {
    pub(crate) id: WindowId,
    pub(crate) xid: XWindow,
    gc: Gcontext,
    pub(crate) spec: tondo::Window,
    pub(crate) output: Output,
    pub(crate) popups: Popups,
    /// 映射了：之前画了也看不见。
    pub(crate) mapped: bool,
    /// 露出来了（服务器不替窗口留画面）、外框宽度变了：下一帧整窗交。
    pub(crate) exposed: bool,
    /// 交了一帧，服务器正往哪个 X 窗口（自己的，或者一块弹出面的）上拷；拷完了是 `None`。
    pub(crate) frame_on: Option<XWindow>,
    /// 最早什么时候画下一帧（上一帧开始画加一次刷新）。
    pub(crate) next_frame: Instant,
    pub(crate) frame_timer: Option<RegistrationToken>,
    /// 智能模式：大片在动得多不多，和换回 CPU 的定时。
    motion: Motion,
    calming: Option<RegistrationToken>,
    /// 按应用要求定好的唤醒时刻。
    pub(crate) wakeup: Armed,
    /// 定时器到点了、露出来了：下一次有机会就画一帧，不管应用说要不要。
    pub(crate) woken: bool,
    previous_frame: Duration,
    /// 读屏软件的适配器；读屏软件连着、要过树以后 `access_active`。
    pub(crate) access: accesskit_unix::Adapter,
    pub(crate) access_active: bool,
    /// 已经给这个窗口设的指针形状。
    pub(crate) shown_cursor: Option<PointerShape>,
    /// 设在 `WM_TRANSIENT_FOR` 上的父窗口。
    transient_for: Option<XWindow>,
    /// 被哪个模态窗口挡着：这时指针、按键不交给应用，按下时把那个窗口提到前面。
    pub(crate) blocked_by: Option<WindowId>,
    /// 上次告诉应用的窗口状态。
    pub(crate) state: Option<WindowState>,
    /// 做过的最近一次「提到前面」。
    pub(crate) activated: Option<Activation>,
    /// 做过（或者开窗时就照着开）的最近一次「改成这么大」。
    pub(crate) resized_to: Option<Resize>,
    /// 拿着的「别黑屏」（经 D-Bus），收掉就撤销。
    pub(crate) awake: Option<crate::inhibit::BusInhibit>,
    /// 自己画的外框。
    pub(crate) frame: WindowFrame,
    /// 要导出（[`tondo::Window::export`]）的、已经把窗口号告诉应用了。
    pub(crate) exported: bool,
}

impl X11Window {
    /// 交了的那一帧服务器还没拷完：这时不画。拷着的弹出面收掉了就不等了：拷完的回信认不出是哪个窗口的，
    /// 再等下去窗口再也不画。
    pub(crate) fn frame_pending(&self) -> bool {
        self.frame_on
            .is_some_and(|xid| xid == self.xid || self.popups.id_of(xid).is_some())
    }

    pub(crate) fn timers(&self) -> impl Iterator<Item = RegistrationToken> + '_ {
        self.wakeup
            .map(|(_, token)| token)
            .into_iter()
            .chain(self.frame_timer)
            .chain(self.calming)
    }

    /// 窗口底现在真画成哪种。
    pub(crate) fn backdrop(&self) -> Backdrop {
        self.spec.backdrop.shown(self.state.unwrap_or_default())
    }

    /// 内容（画布）多大，物理像素；X 窗口还要加上两边的外框。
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
    pub(crate) fn physical(&self, logical: (u32, u32)) -> (u32, u32) {
        let scale = |value: u32| ((f64::from(value) * self.scale).round() as u32).max(1);
        (scale(logical.0), scale(logical.1))
    }

    /// 大小由我们定时内容真用多大（物理像素）：不比屏幕上能放的大（小屏、高缩放的笔记本上，默认的大小会伸到
    /// 屏幕外面），不比最小的小。
    pub(crate) fn own_size(
        &self,
        wanted: (u32, u32),
        least: (u32, u32),
    ) -> Result<(u32, u32), ReplyOrIdError> {
        // 每个工作区一组（左、上、宽、高），任务栏都在同一处：看第一组。没有窗口管理器时是整个屏幕。
        let area = self
            .conn
            .get_property(
                false,
                self.root,
                self.atoms._NET_WORKAREA,
                AtomEnum::CARDINAL,
                0,
                4,
            )?
            .reply()?;
        let area: Vec<u32> = area.value32().into_iter().flatten().collect();
        let root = &self.conn.setup().roots[self.screen];
        let room = match area[..] {
            [_, _, width, height] => (width, height),
            _ => (root.width_in_pixels.into(), root.height_in_pixels.into()),
        };
        let (wanted, least) = (self.physical(wanted), self.physical(least));
        Ok((
            wanted.0.min(room.0).max(least.0),
            wanted.1.min(room.1).max(least.1),
        ))
    }

    /// 建窗口，还不映射：父窗口设好了再映射（[`Self::map_window`]），窗口管理器映射时按它摆位置。
    pub(crate) fn create_window(&mut self, spec: tondo::Window) -> Result<XWindow, ReplyOrIdError> {
        let mut frame = self.new_frame(spec.fullscreen);
        let conn = &*self.conn;
        let xid = conn.generate_id()?;
        // 带着「改成这么大」开的窗口按它开，这一次就算做过了。
        let wanted = spec.resize.as_ref().map_or(spec.size, Resize::size);
        let (width, height) = self.own_size(wanted, spec.min_size)?;
        let initial_resize = spec.resize.clone();
        let outer = |content: u32| content + 2 * frame.margin as u32;
        frame.outer = (outer(width), outer(height));
        conn.create_window(
            self.visual.depth,
            xid,
            self.root,
            0,
            0,
            frame.outer.0 as u16,
            frame.outer.1 as u16,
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
        let kind = match spec.modal {
            true => atoms._NET_WM_WINDOW_TYPE_DIALOG,
            false => atoms._NET_WM_WINDOW_TYPE_NORMAL,
        };
        conn.change_property32(
            PropMode::REPLACE,
            xid,
            atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[kind],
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
        self.set_icon(xid, spec.icon.as_ref())?;
        self.hide_window_manager_frame(xid)?;
        // 映射以前直接写属性，窗口管理器映射时照它（映射以后要发消息，见 `change_wm_state`）。
        let states: Vec<_> = [
            (spec.fullscreen, self.atoms._NET_WM_STATE_FULLSCREEN),
            (spec.modal, self.atoms._NET_WM_STATE_MODAL),
        ]
        .into_iter()
        .filter_map(|(wanted, state)| wanted.then_some(state))
        .collect();
        if !states.is_empty() {
            conn.change_property32(
                PropMode::REPLACE,
                xid,
                self.atoms._NET_WM_STATE,
                AtomEnum::ATOM,
                &states,
            )?;
        }
        let gc = conn.generate_id()?;
        conn.create_gc(gc, xid, &CreateGCAux::new().graphics_exposures(0))?;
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
            frame_on: None,
            next_frame: Instant::now(),
            frame_timer: None,
            motion: Motion::default(),
            calming: None,
            wakeup: None,
            woken: true,
            previous_frame: Duration::ZERO,
            access_active: false,
            shown_cursor: None,
            transient_for: None,
            exported: false,
            blocked_by: None,
            state: None,
            activated: None,
            resized_to: initial_resize,
            awake: None,
            frame,
        });
        // 映射以前说好外框多宽：窗口管理器摆位置时按内容算。
        self.announce_frame(self.windows.len() - 1)?;
        Ok(xid)
    }

    /// 新窗口在哪块屏幕上：X 这边按整个屏幕（根窗口）算，多块显示器拼成的大屏也当一块（要分清得问 RandR，还没做）。
    pub(crate) fn tell_screen(&mut self, xid: XWindow) {
        let Some((index, None)) = self.locate(xid) else {
            return;
        };
        let root = &self.conn.setup().roots[self.screen];
        let screen = tondo::Screen {
            pixels: (
                u32::from(root.width_in_pixels),
                u32::from(root.height_in_pixels),
            ),
            scale: self.scale,
        };
        let id = self.windows[index].id;
        self.app.screen(id, screen);
    }

    pub(crate) fn map_window(&self, xid: XWindow) -> Result<(), ReplyOrIdError> {
        self.conn.map_window(xid)?;
        Ok(())
    }

    /// 各窗口照应用报的设 `WM_TRANSIENT_FOR`：窗口管理器把它当父窗口的对话框，放在上面、跟着走。父窗口
    /// 没开着、句柄是 Wayland 的时候删掉。建完、收完窗口以后调：父窗口可能排在后面才建，收了的父窗口
    /// 也要从孩子身上摘掉。
    pub(crate) fn sync_parents(&mut self) -> Result<(), ReplyOrIdError> {
        for index in 0..self.windows.len() {
            let windows = &self.windows;
            let wanted = match &windows[index].spec.parent {
                Some(Parent::Window(_)) => own_parent(windows.len(), |at| &windows[at].spec, index)
                    .map(|parent| windows[parent].xid),
                Some(Parent::X11(xid)) => Some(*xid),
                Some(Parent::Wayland(_)) | None => None,
            };
            let top = &windows[index];
            if top.transient_for == wanted {
                continue;
            }
            match wanted {
                Some(parent) => self.conn.change_property32(
                    PropMode::REPLACE,
                    top.xid,
                    AtomEnum::WM_TRANSIENT_FOR,
                    AtomEnum::WINDOW,
                    &[parent],
                )?,
                None => self
                    .conn
                    .delete_property(top.xid, AtomEnum::WM_TRANSIENT_FOR.into())?,
            };
            self.windows[index].transient_for = wanted;
        }
        self.sync_blockers();
        Ok(())
    }

    /// 各窗口被谁挡着跟上（[`tondo::Window::modal`]）；刚被挡住、指针还在上面的当指针离开了（悬停的不再亮着）。
    fn sync_blockers(&mut self) {
        let windows = &self.windows;
        let blockers = modal_blockers(windows.len(), |at| &windows[at].spec);
        for (index, blocker) in blockers.into_iter().enumerate() {
            let blocked_by = blocker.map(|modal| self.windows[modal].id);
            let top = &mut self.windows[index];
            let newly = blocked_by.is_some() && top.blocked_by.is_none();
            top.blocked_by = blocked_by;
            if newly && self.pointer_window == Some(top.id) {
                let window = top.id;
                self.dispatch_input(window, InputEvent::PointerLeft);
            }
        }
    }

    /// 窗口 `index` 被模态窗口挡着时，这件事交不交给应用；不交的按下把挡着的那个提到前面。
    pub(crate) fn let_through(&self, index: usize, event: &InputEvent) -> bool {
        let Some(modal) = self.windows[index].blocked_by else {
            return true;
        };
        if crate::parent::reaches_blocked_window(event) {
            return true;
        }
        if let (InputEvent::PointerPressed { .. }, Some(modal)) = (event, self.index_of(modal)) {
            self.request_activation(modal, self.last_time);
        }
        false
    }

    /// 应用改了标题、最小尺寸、窗口底（父窗口在 [`Self::sync_parents`] 里跟上）。
    pub(crate) fn update_window(
        &mut self,
        index: usize,
        spec: tondo::Window,
    ) -> Result<(), ReplyOrIdError> {
        let (xid, old) = (self.windows[index].xid, &self.windows[index].spec);
        let title = spec.title != old.title;
        let fullscreen = (spec.fullscreen != old.fullscreen).then_some(spec.fullscreen);
        let modal = (spec.modal != old.modal).then_some(spec.modal);
        if spec.icon != old.icon {
            self.set_icon(xid, spec.icon.as_ref())?;
        }
        if title {
            self.set_title(xid, &spec.title)?;
        }
        if let Some(fullscreen) = fullscreen {
            let state = self.atoms._NET_WM_STATE_FULLSCREEN;
            self.change_wm_state(index, state, fullscreen);
        }
        if let Some(modal) = modal {
            self.change_wm_state(index, self.atoms._NET_WM_STATE_MODAL, modal);
        }
        self.windows[index].spec = spec;
        // 最小尺寸、窗口底（不透明、模糊的区域）变了的话说一声。
        self.announce_frame(index)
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

    /// 任务栏、切换窗口时的图标（`_NET_WM_ICON`，几种大小），没给的删掉（窗口管理器按程序名找）。
    fn set_icon(&self, xid: XWindow, icon: Option<&tondo::Image>) -> Result<(), ReplyOrIdError> {
        let property = self.atoms._NET_WM_ICON;
        match icon {
            Some(icon) => self.conn.change_property32(
                PropMode::REPLACE,
                xid,
                property,
                AtomEnum::CARDINAL,
                &crate::icon::x11_icon(icon),
            )?,
            None => self.conn.delete_property(xid, property)?,
        };
        Ok(())
    }

    /// 窗口管理器摆好、改了窗口的大小。
    pub(crate) fn configured(&mut self, event: ConfigureNotifyEvent) {
        let Some((index, None)) = self.locate(event.window) else {
            return;
        };
        self.windows[index].frame.outer = (u32::from(event.width), u32::from(event.height));
        if let Err(error) = self.fit_content(index) {
            self.fail(error.into());
        }
    }

    pub(crate) fn mapped(&mut self, xid: XWindow) {
        if let Some((index, None)) = self.locate(xid) {
            let top = &mut self.windows[index];
            top.mapped = true;
            top.woken = true;
            self.refresh_window_state(xid);
            self.tell_exported();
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

    /// 缩放变了：窗口大小（物理像素）不变，外框宽度跟着缩放变，按新缩放重排重画。
    pub(crate) fn rescaled(&mut self, index: usize) {
        let top = &mut self.windows[index];
        let (width, height) = top.size();
        top.exposed = true;
        top.woken = true;
        self.app
            .configure(top.id, Size { width, height }, self.scale);
        if let Err(error) = self.fit_content(index) {
            self.fail(error.into());
        }
    }

    /// 画一帧：先窗口、再每块弹出面。
    pub(crate) fn draw(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        self.sync_rendering(index)?;
        let style = self.app.frame_style();
        let top = &mut self.windows[index];
        let bounds = top.output.bounds();
        let content = Size {
            width: bounds.width as u32,
            height: bounds.height as u32,
        };
        if top.frame.refresh(&style, content, self.scale) {
            top.output.change_frame();
        }
        let decorated = top.frame.decorated();
        top.output
            .begin(&self.conn, self.shared_memory, decorated.as_ref())?;
        if std::mem::take(&mut top.exposed) {
            top.output.expose();
        }
        top.woken = false;
        let started = Instant::now();
        let frame = FrameContext {
            now: started,
            previous_frame: top.previous_frame,
        };
        let damage = top.output.paint(decorated.as_ref(), |target| {
            let mut damage = Damage::default();
            self.app.paint(top.id, frame, target, &mut damage);
            damage
        });
        self.watch_motion(index, started, &damage);
        self.sync_popups(index)?;
        let top = &mut self.windows[index];
        // 这一帧画的时候换了配色（换主题时的渐变）：外框是照画之前的画的，再来一帧跟上。
        if self.app.frame_style() != style {
            top.woken = true;
        }
        // 外面留了一圈时窗口上有透明的阴影和圆角，不管应用的窗口底是什么都要按透明度混。
        let drawable = Drawable {
            xid: top.xid,
            gc: top.gc,
            size: top.frame.outer,
            origin: (0, 0),
            translucent: top.frame.margin > 0 || top.backdrop() != Backdrop::Opaque,
        };
        let decorated = top.frame.decorated();
        let sent = top
            .output
            .present(&self.conn, &drawable, &damage, decorated)?;
        let xid = drawable.xid;
        let window = self.sent(index, sent).then_some(xid);
        let popup = self.present_popups(index)?;
        let top = &mut self.windows[index];
        top.frame_on = window.or(popup);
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

    /// 应用要的画法和窗口现在用的不一样（开始、结束用显卡，显卡用不了了）：窗口和它的弹出面都换上新的画布，
    /// 应用看到新画布会整面画。
    fn sync_rendering(&mut self, index: usize) -> Result<(), ReplyOrIdError> {
        let top = &mut self.windows[index];
        let wanted = self.gpu.wanted(&*self.app, top.id, &mut top.motion);
        if top.output.uses(wanted.as_ref()) {
            return Ok(());
        }
        let (xid, size) = (top.xid, top.size());
        let mut output = self.output_for(wanted, xid);
        output.resize(size.0, size.1);
        let old = std::mem::replace(&mut self.windows[index].output, output);
        old.destroy(&self.conn);
        self.switch_popups(index);
        self.gpu.release_unused();
        Ok(())
    }

    /// 智能模式：记下在 `now` 画的这一帧变了 `damage`；用上显卡了就定时去看停没停下来。
    fn watch_motion(&mut self, index: usize, now: Instant, damage: &Damage) {
        let top = &mut self.windows[index];
        if self.gpu.rendering(&*self.app, top.id) != Rendering::Auto {
            return;
        }
        top.motion.drawn(now, damage);
        let Some(calm) = top.motion.calm_at().filter(|_| top.calming.is_none()) else {
            return;
        };
        let window = top.id;
        top.calming = Some(motion::watch(&self.loop_handle, calm, move |client| {
            let index = client.index_of(window)?;
            let motion = &mut client.windows[index].motion;
            if motion.wants_gpu(Instant::now()) {
                return motion.calm_at();
            }
            client.windows[index].calming = None;
            if let Err(error) = client.draw(index) {
                client.fail(error.into());
            }
            client.gpu.release_unused();
            client.after_event();
            None
        }));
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
        for top in &mut self.windows {
            top.frame_on.take_if(|awaited| *awaited == drawable);
        }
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
        let words = event.data.as_data32();
        if event.type_ == self.atoms.WM_PROTOCOLS && words[0] == self.atoms.WM_DELETE_WINDOW {
            self.dispatch_input(window, InputEvent::CloseRequested);
        } else {
            self.drag_message(window, event.type_, words);
        }
    }
}
