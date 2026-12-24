//! 和 X 服务器的连接，应用的窗口们。和 Wayland 后端一个样子：应用报哪些窗口就开哪些，每处理完一批
//! 事件、一个定时、一次叫醒，照应用现在报的建、收窗口，再看各窗口要不要画。
//!
//! X11 不告诉程序屏幕什么时候刷新：一帧交上去以后等服务器拷完（MIT-SHM 的回信）再画下一帧，两帧至少
//! 隔一次刷新（按显示器的刷新率），动画不会画得比屏幕快。

use std::os::fd::{AsFd, BorrowedFd};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use calloop::channel::{self, Sender};
use calloop::generic::Generic;
use calloop::ping::make_ping;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use tondo::{Application, InputEvent, Modifiers, Parent, WindowId, WindowRequests};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xproto::{
    ColormapAlloc, ConnectionExt as _, Timestamp, VisualClass, Visualid, Window as XWindow,
};
use x11rb::protocol::Event;
use x11rb::resource_manager;
use x11rb::xcb_ffi::XCBConnection;

use super::atoms::Atoms;
use super::clipboard::Clipboard;
use super::dnd::Dnd;
use super::ime::Ime;
use super::input::{Cursors, Keyboard};
use super::state::startup_id;
use super::window::X11Window;
use crate::access::AccessEvent;
use crate::bus::Bus;
use crate::gpu::Gpu;
use crate::launch::Launches;
use crate::tray::TrayService;
use crate::RunError;

/// 没量到刷新率时按这个。
const DEFAULT_REFRESH: f64 = 60.0;

/// 窗口用的视觉：有 32 位的就用它（窗口能半透明，混合器把后面透出来），不然用屏幕默认的。
#[derive(Clone, Copy)]
pub(crate) struct Visual {
    pub(crate) id: Visualid,
    pub(crate) depth: u8,
    pub(crate) colormap: u32,
}

/// 连接交给事件循环盯着：有东西可读就醒。
struct Socket(Rc<XCBConnection>);

impl AsFd for Socket {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

pub(crate) fn run(app: Box<dyn Application>, app_id: &str) -> Result<(), RunError> {
    let (conn, screen) = XCBConnection::connect(None)?;
    let conn = Rc::new(conn);
    let atoms = Atoms::new(&*conn)?.reply()?;
    let root = conn.setup().roots[screen].root;
    let visual = pick_visual(&conn, screen)?;
    let shared_memory = conn
        .shm_query_version()
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .is_some();
    let resources = resource_manager::new_from_default(&*conn)?;
    let mut event_loop = EventLoop::<Client>::try_new()?;
    event_loop
        .handle()
        .insert_source(
            Generic::new(Socket(Rc::clone(&conn)), Interest::READ, Mode::Level),
            |_, _, client| {
                client.drain_events();
                Ok(PostAction::Continue)
            },
        )
        .map_err(|error| error.error)?;
    let (access_events, access_channel) = channel::channel();
    event_loop
        .handle()
        .insert_source(access_channel, |event, (), client| {
            if let channel::Event::Msg(event) = event {
                client.access_event(event);
            }
        })
        .map_err(|error| error.error)?;
    let bus = crate::bus::start(&event_loop.handle(), |client: &mut Client, message| {
        message.deliver(&mut *client.app);
        client.after_event();
    })?;
    let mut client = Client {
        bus,
        tray: None,
        keyboard: Keyboard::new(&conn)?,
        cursors: Cursors::new(&conn, screen, &resources)?,
        ime: Ime::new(&conn, screen),
        clipboard: Clipboard::new(&conn, root)?,
        dnd: Dnd::default(),
        scale: scale_of(&resources),
        frame_interval: refresh_interval(&conn, root),
        conn,
        screen,
        root,
        visual,
        atoms,
        shared_memory,
        app,
        app_id: app_id.to_owned(),
        windows: Vec::new(),
        modifiers: Modifiers::default(),
        keyboard_window: None,
        pointer_window: None,
        last_time: x11rb::CURRENT_TIME,
        last_press: (0, 0),
        wm_shows_menu: false,
        wm_knows_frames: false,
        composited: false,
        can_blur: false,
        startup_id: startup_id(),
        launches: Launches::default(),
        access_events,
        gpu: Gpu::new(),
        loop_handle: event_loop.handle(),
        failure: None,
        exit: false,
    };
    // 别的线程叫醒：eventfd 只是写一下，几次叫醒在事件循环里合成一次。
    let (ping, woken) = make_ping().map_err(calloop::Error::from)?;
    event_loop
        .handle()
        .insert_source(woken, |(), &mut (), client| {
            client.app.woken();
            client.after_event();
        })
        .map_err(|error| error.error)?;
    client.app.set_waker(Arc::new(move || ping.ping()));
    client.watch_root()?;
    let supported = client
        .atom_list(root, client.atoms._NET_SUPPORTED)
        .unwrap_or_default();
    client.wm_shows_menu = supported.contains(&client.atoms._GTK_SHOW_WINDOW_MENU);
    client.wm_knows_frames = supported.contains(&client.atoms._GTK_FRAME_EXTENTS);
    client.composited = client.watch_compositor()?;
    client.can_blur = client.compositor_blurs();
    client.sync_windows();
    client.after_event();
    while !client.exit {
        // 回信里夹带读进来的事件不会让连接再变得可读：睡之前先把排着的处理完。
        client.drain_events();
        client.conn.flush()?;
        event_loop.dispatch(None, &mut client)?;
    }
    for window in std::mem::take(&mut client.windows) {
        window.destroy(&client.conn);
    }
    let _ = client.conn.flush();
    client.failure.map_or(Ok(()), Err)
}

pub(crate) struct Client {
    /// 会话总线上的事（系统设置、托盘、不让屏幕变黑）。
    pub(crate) bus: Bus,
    /// 托盘里的图标（应用报着时）。
    tray: Option<TrayService>,
    pub(crate) conn: Rc<XCBConnection>,
    pub(crate) screen: usize,
    pub(crate) root: XWindow,
    pub(crate) visual: Visual,
    pub(crate) atoms: Atoms,
    /// 服务器有 MIT-SHM：画面经共享内存交。
    pub(crate) shared_memory: bool,
    /// 按 `Xft.dpi` 定的缩放（X11 下整个屏幕一个）。
    pub(crate) scale: f64,
    /// 两帧至少隔多久（一次刷新）。
    pub(crate) frame_interval: Duration,
    pub(crate) app: Box<dyn Application>,
    pub(crate) app_id: String,
    /// 开着的窗口，按建的先后。
    pub(crate) windows: Vec<X11Window>,
    pub(crate) keyboard: Keyboard,
    pub(crate) modifiers: Modifiers,
    /// 键盘焦点、指针在哪个窗口（或它的弹出面）上。
    pub(crate) keyboard_window: Option<WindowId>,
    pub(crate) pointer_window: Option<WindowId>,
    pub(crate) cursors: Cursors,
    pub(crate) ime: Ime,
    pub(crate) clipboard: Clipboard,
    pub(crate) dnd: Dnd,
    /// 最近一次用户输入的时刻：占剪贴板、抓指针都要拿它。
    pub(crate) last_time: Timestamp,
    /// 最近一次按下时指针在屏幕上的位置：让窗口管理器拖窗口、弹窗口菜单时要。
    pub(crate) last_press: (i16, i16),
    /// 窗口管理器认 `_GTK_SHOW_WINDOW_MENU`（右键自己画的标题栏弹出它的窗口菜单）。
    pub(crate) wm_shows_menu: bool,
    /// 窗口管理器认 `_GTK_FRAME_EXTENTS`（阴影那一圈不算窗口）：不认的不画阴影。
    pub(crate) wm_knows_frames: bool,
    /// 屏幕上有混合器在跑：窗口、菜单透明的地方透出后面，没有时是黑的。
    pub(crate) composited: bool,
    /// 混合器会模糊窗口后面（[`Client::compositor_blurs`]）。
    pub(crate) can_blur: bool,
    /// 程序自己启动时的启动通知编号，还没用在第一个窗口上。
    startup_id: Option<String>,
    /// 应用要开的别的程序，给过令牌的。
    pub(crate) launches: Launches,
    pub(crate) access_events: Sender<AccessEvent>,
    /// 用显卡画时的显卡、现在该用什么画。
    pub(crate) gpu: Gpu,
    pub(crate) loop_handle: LoopHandle<'static, Client>,
    /// 建不出窗口、连接断了：退出，[`run`] 把它交回去。
    failure: Option<RunError>,
    exit: bool,
}

impl Client {
    pub(crate) fn index_of(&self, window: WindowId) -> Option<usize> {
        self.windows.iter().position(|top| top.id == window)
    }

    /// X 窗口是哪个窗口的：窗口本身，或者它的一块弹出面（第二个是弹出面的编号）。
    pub(crate) fn locate(&self, xid: XWindow) -> Option<(usize, Option<u64>)> {
        self.windows.iter().enumerate().find_map(|(index, top)| {
            if top.xid == xid {
                return Some((index, None));
            }
            top.popups.id_of(xid).map(|popup| (index, Some(popup)))
        })
    }

    /// 根窗口上要看的：缩放（`Xft.dpi` 在 `RESOURCE_MANAGER` 里）变了。
    fn watch_root(&self) -> Result<(), RunError> {
        use x11rb::protocol::xproto::{ChangeWindowAttributesAux, EventMask};
        self.conn.change_window_attributes(
            self.root,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        Ok(())
    }

    /// 混合器占着这个选区：盯着它（开着程序时混合器也会开、关），返回现在有没有。
    fn watch_compositor(&self) -> Result<bool, RunError> {
        use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
        let name = format!("_NET_WM_CM_S{}", self.screen);
        let selection = self.conn.intern_atom(false, name.as_bytes())?.reply()?.atom;
        // 用这个扩展以前要先对一下版本；盯选区从第一版就有。
        self.conn.xfixes_query_version(1, 0)?.reply()?;
        self.conn.xfixes_select_selection_input(
            self.root,
            selection,
            SelectionEventMask::SET_SELECTION_OWNER
                | SelectionEventMask::SELECTION_WINDOW_DESTROY
                | SelectionEventMask::SELECTION_CLIENT_CLOSE,
        )?;
        let owner = self.conn.get_selection_owner(selection)?.reply()?.owner;
        Ok(owner != x11rb::NONE)
    }

    /// 各窗口重新读一遍状态，变了的告诉应用。
    fn refresh_window_states(&mut self) {
        let windows: Vec<_> = self.windows.iter().map(|top| top.xid).collect();
        for window in windows {
            self.refresh_window_state(window);
        }
    }

    /// 混合器会不会模糊窗口后面：会的在根窗口上挂着这个属性（里面是空的），关了特效就摘掉。
    fn compositor_blurs(&self) -> bool {
        self.atom_list(self.root, self.atoms._KDE_NET_WM_BLUR_BEHIND_REGION)
            .is_some()
    }

    /// 照应用现在报的建、收窗口，标题、最小尺寸、窗口底跟着改；窗口一个都不报、也没有托盘图标了就退出。
    pub(crate) fn sync_windows(&mut self) {
        let wanted = self.app.windows();
        // 只剩托盘图标的、窗口关了还在做完事的不退出。
        if wanted.is_empty() && self.app.tray().is_none() && !self.app.background_work() {
            self.exit = true;
        }
        let mut index = 0;
        while index < self.windows.len() {
            if wanted
                .iter()
                .any(|window| window.id == self.windows[index].id)
            {
                index += 1;
                continue;
            }
            let closed = self.windows.remove(index);
            for token in closed.timers() {
                self.loop_handle.remove(token);
            }
            self.ime.forget(closed.id);
            self.pointer_window = self.pointer_window.filter(|id| *id != closed.id);
            self.keyboard_window = self.keyboard_window.filter(|id| *id != closed.id);
            closed.destroy(&self.conn);
            self.gpu.release_unused();
        }
        let mut created = Vec::new();
        for spec in wanted {
            let synced = match self.windows.iter().position(|top| top.id == spec.id) {
                Some(index) => self.update_window(index, spec),
                None => self.create_window(spec).map(|xid| created.push(xid)),
            };
            if let Err(error) = synced {
                self.fail(error.into());
            }
        }
        // 启动时的编号给第一个新建的窗口：映射前记在窗口上（窗口管理器按它给焦点），映射后告诉启动反馈停下。
        let startup = match created.first() {
            Some(xid) => self.startup_id.take().map(|id| (*xid, id)),
            None => None,
        };
        let shown = (|| {
            self.sync_parents()?;
            if let Some((xid, id)) = &startup {
                self.set_startup_id(*xid, id)?;
            }
            for xid in &created {
                self.map_window(*xid)?;
                self.tell_screen(*xid);
            }
            if let Some((xid, id)) = &startup {
                self.finish_startup(*xid, id);
            }
            for index in 0..self.windows.len() {
                self.sync_keep_awake(index);
            }
            (0..self.windows.len()).try_for_each(|index| {
                self.sync_resize(index)?;
                self.sync_activation(index)
            })
        })();
        if let Err(error) = shown {
            self.fail(error.into());
        }
    }

    /// 要导出、映射了的窗口：把窗口号告诉应用（一个窗口一次），别的连接拿它当父窗口。映射了（服务器说的）以后调。
    pub(crate) fn tell_exported(&mut self) {
        let exported: Vec<_> = self
            .windows
            .iter_mut()
            .filter(|top| top.spec.export && top.mapped && !top.exported)
            .map(|top| {
                top.exported = true;
                (top.id, top.xid)
            })
            .collect();
        for (window, xid) in exported {
            self.dispatch_input(window, InputEvent::Exported(Parent::X11(xid)));
        }
    }

    pub(crate) fn fail(&mut self, error: RunError) {
        self.failure.get_or_insert(error);
        self.exit = true;
    }

    /// 把一个输入交给窗口 `window`，执行它要窗口做的事，再把它要的交回去（拖放时要看能不能放）。
    /// 已经收掉的窗口不交。一批输入都交完后再调用 [`Self::after_event`]。
    pub(crate) fn dispatch_input(&mut self, window: WindowId, event: InputEvent) -> WindowRequests {
        let mut requests = WindowRequests::default();
        let Some(index) = self.index_of(window) else {
            return requests;
        };
        if !self.let_through(index, &event) {
            return requests;
        }
        self.app.input(window, event, &mut requests);
        self.apply_requests(index, window, &mut requests);
        requests
    }

    /// 窗口 `window`（排第 `index`）的应用这次要的：退出、窗口的事、剪贴板和拖出去。
    fn apply_requests(&mut self, index: usize, window: WindowId, requests: &mut WindowRequests) {
        if requests.quit {
            self.exit = true;
        }
        if let Some(action) = requests.window {
            self.window_action(index, action);
        }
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

    /// 不是哪次输入带出来的请求（[`Application::window_requests`]）。
    fn sync_window_requests(&mut self) {
        for index in 0..self.windows.len() {
            let window = self.windows[index].id;
            let mut requests = WindowRequests::default();
            self.app.window_requests(window, &mut requests);
            self.apply_requests(index, window, &mut requests);
        }
    }

    /// 处理完一批事件、一个定时、一次叫醒：照应用报的建、收窗口，输入法、指针形状跟上，各窗口要画的
    /// 画（到了下一次刷新的话）、定时跟上，读屏软件连着的给新树。
    pub(crate) fn after_event(&mut self) {
        self.sync_windows();
        crate::tray::sync(&mut self.tray, self.app.tray(), &self.bus, &self.app_id);
        self.sync_window_requests();
        self.sync_launches();
        self.sync_clipboard_writes();
        self.sync_text_input();
        self.refresh_pointer_shape();
        let now = Instant::now();
        // 一个窗口画的时候可能重新描述了所有窗口：已经看过的也许又要画了，从头再看（每个窗口这一次
        // 最多画一帧）。
        let mut drawn = vec![false; self.windows.len()];
        while let Some(index) =
            (0..self.windows.len()).find(|&index| !drawn[index] && self.wants_redraw(index))
        {
            drawn[index] = true;
            if now < self.windows[index].next_frame {
                self.arm_frame_timer(index);
                continue;
            }
            if let Err(error) = self.draw(index) {
                self.fail(error.into());
            }
        }
        for index in 0..self.windows.len() {
            // 画了却什么都没交（动画这一帧看不出变化）：等不到服务器回信，到下一次刷新再来。
            if self.wants_redraw(index) {
                self.arm_frame_timer(index);
            }
            self.sync_wakeup(index);
        }
        self.sync_accessibility();
    }

    /// 映射了、上一帧服务器拷完了，应用要画（或者定时到了、露出来了，不管应用说要不要）。
    fn wants_redraw(&self, index: usize) -> bool {
        let top = &self.windows[index];
        top.mapped && !top.frame_pending && (top.woken || self.app.wants_frame(top.id))
    }

    /// 没到下一次刷新：到了再来（定一个就够）。
    fn arm_frame_timer(&mut self, index: usize) {
        let top = &mut self.windows[index];
        if top.frame_timer.is_some() {
            return;
        }
        let window = top.id;
        let inserted = self.loop_handle.insert_source(
            Timer::from_deadline(top.next_frame),
            move |_, _, client| {
                if let Some(index) = client.index_of(window) {
                    client.windows[index].frame_timer = None;
                }
                client.after_event();
                TimeoutAction::Drop
            },
        );
        self.windows[index].frame_timer = inserted.ok();
    }

    /// 让事件循环在窗口 `index` 要求的时刻醒来；时刻变了就换掉原来的定时器。
    fn sync_wakeup(&mut self, index: usize) {
        let top = &mut self.windows[index];
        let wanted = self.app.next_wakeup(top.id);
        if top.wakeup.as_ref().map(|(at, _)| *at) == wanted {
            return;
        }
        if let Some((_, token)) = top.wakeup.take() {
            self.loop_handle.remove(token);
        }
        let Some(at) = wanted else {
            return;
        };
        let window = top.id;
        let inserted =
            self.loop_handle
                .insert_source(Timer::from_deadline(at), move |_, _, client| {
                    if let Some(index) = client.index_of(window) {
                        client.windows[index].wakeup = None;
                        client.windows[index].woken = true;
                    }
                    client.after_event();
                    TimeoutAction::Drop
                });
        if let Ok(token) = inserted {
            self.windows[index].wakeup = Some((at, token));
        }
    }

    /// 读进来的事件都处理完，有处理的就跟上应用。
    pub(crate) fn drain_events(&mut self) {
        let mut handled = false;
        loop {
            match self.conn.poll_for_event() {
                Ok(Some(event)) => {
                    self.handle_event(event);
                    handled = true;
                }
                Ok(None) => break,
                Err(error) => {
                    self.fail(error.into());
                    return;
                }
            }
        }
        if handled {
            self.after_event();
        }
    }

    fn handle_event(&mut self, event: Event) {
        if self.filter_ime(&event) {
            return;
        }
        match event {
            Event::Expose(event) if event.count == 0 => self.exposed(event.window),
            Event::ConfigureNotify(event) => self.configured(event),
            Event::MapNotify(event) => self.mapped(event.window),
            Event::ClientMessage(event) => self.client_message(event),
            Event::KeyPress(event) => self.key_pressed(event),
            Event::KeyRelease(event) => self.key_released(event),
            Event::ButtonPress(event) => self.button(event, true),
            Event::ButtonRelease(event) => self.button(event, false),
            Event::MotionNotify(event) => self.pointer_moved(event),
            Event::EnterNotify(event) => self.pointer_entered(event),
            Event::LeaveNotify(event) => self.pointer_left(event),
            Event::FocusIn(event) => self.focus_changed(event.event, event.mode, true),
            Event::FocusOut(event) => self.focus_changed(event.event, event.mode, false),
            Event::PropertyNotify(event) => self.property_changed(event),
            Event::SelectionRequest(event) => self.selection_requested(event),
            Event::SelectionNotify(event) => self.selection_arrived(event),
            Event::SelectionClear(event) => self.selection_lost(event),
            Event::XfixesSelectionNotify(event) => {
                self.composited = event.owner != x11rb::NONE;
                self.refresh_window_states();
            }
            Event::ShmCompletion(event) => self.frame_done(event.drawable),
            Event::XkbStateNotify(event) => self.keyboard_state(event),
            Event::XkbNewKeyboardNotify(_) | Event::XkbMapNotify(_) => self.keymap_changed(),
            // X 的错误是事后报的、不打断程序：不打出来请求写错了也看不出。
            Event::Error(error) => eprintln!("X 服务器报错：{error:?}"),
            _ => {}
        }
    }

    /// 窗口管理器改了窗口的状态：告诉应用。根窗口的 `RESOURCE_MANAGER` 变了（改了缩放、光标主题和大小）：
    /// 各窗口按新缩放重排重画，光标按新主题重新找。
    fn property_changed(&mut self, event: x11rb::protocol::xproto::PropertyNotifyEvent) {
        if [self.atoms._NET_WM_STATE, self.atoms._NET_WM_ALLOWED_ACTIONS].contains(&event.atom) {
            self.refresh_window_state(event.window);
            return;
        }
        if event.window == self.root && event.atom == self.atoms._KDE_NET_WM_BLUR_BEHIND_REGION {
            self.can_blur = self.compositor_blurs();
            self.refresh_window_states();
            return;
        }
        if event.window != self.root || event.atom != self.atoms.RESOURCE_MANAGER {
            self.clipboard_property(event);
            return;
        }
        let Ok(resources) = resource_manager::new_from_default(&*self.conn) else {
            return;
        };
        if let Ok(cursors) = Cursors::new(&self.conn, self.screen, &resources) {
            std::mem::replace(&mut self.cursors, cursors).free(&self.conn);
            for top in &mut self.windows {
                top.shown_cursor = None;
            }
        }
        let scale = scale_of(&resources);
        if scale != self.scale {
            self.scale = scale;
            for index in 0..self.windows.len() {
                self.rescaled(index);
            }
        }
    }
}

/// 32 位的 TrueColor 视觉（带透明通道），没有就用屏幕默认的。
fn pick_visual(conn: &XCBConnection, screen: usize) -> Result<Visual, RunError> {
    let screen = &conn.setup().roots[screen];
    let argb = screen
        .allowed_depths
        .iter()
        .filter(|depth| depth.depth == 32)
        .flat_map(|depth| depth.visuals.iter())
        .find(|visual| visual.class == VisualClass::TRUE_COLOR);
    let Some(argb) = argb else {
        return Ok(Visual {
            id: screen.root_visual,
            depth: screen.root_depth,
            colormap: screen.default_colormap,
        });
    };
    let colormap = conn.generate_id()?;
    conn.create_colormap(ColormapAlloc::NONE, colormap, screen.root, argb.visual_id)?;
    Ok(Visual {
        id: argb.visual_id,
        depth: 32,
        colormap,
    })
}

/// `Xft.dpi` 按 96 算一倍；没设是一倍。
fn scale_of(resources: &resource_manager::Database) -> f64 {
    resources
        .get_value::<f64>("Xft.dpi", "")
        .ok()
        .flatten()
        .filter(|dpi| *dpi > 0.0)
        .map_or(1.0, |dpi| dpi / 96.0)
}

/// 第一块亮着的显示器的刷新率换成两帧的间隔；量不到按 60。
fn refresh_interval(conn: &XCBConnection, root: XWindow) -> Duration {
    let rate = conn
        .randr_get_screen_resources_current(root)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .and_then(|resources| {
            resources
                .crtcs
                .iter()
                .filter_map(|crtc| {
                    conn.randr_get_crtc_info(*crtc, resources.config_timestamp)
                        .ok()?
                        .reply()
                        .ok()
                })
                .find(|crtc| crtc.mode != 0)
                .and_then(|crtc| resources.modes.iter().find(|mode| mode.id == crtc.mode))
                .map(|mode| {
                    let dots = f64::from(mode.htotal) * f64::from(mode.vtotal);
                    f64::from(mode.dot_clock) / dots
                })
        })
        .filter(|rate| rate.is_finite() && *rate >= 20.0)
        .unwrap_or(DEFAULT_REFRESH);
    Duration::from_secs_f64(1.0 / rate)
}
