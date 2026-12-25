//! 和合成器的连接，应用的窗口们。全局的（座位、剪贴板、输入法、事件循环）在 [`Client`] 里，每个窗口一个
//! [`Toplevel`]。应用报哪些窗口就开哪些（[`Application::windows`]）：事件循环每醒来一次，把这次的事（合成器的
//! 一批事件、定时、叫醒）处理完，照应用现在报的建、收窗口，再看各窗口要不要画。

use std::sync::Arc;

use smithay_client_toolkit::activation::ActivationState;
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::channel::{self, Sender};
use smithay_client_toolkit::reexports::calloop::ping::make_ping;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{self, EventLoop, LoopHandle, RegistrationToken};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, RepeatInfo};
use smithay_client_toolkit::seat::pointer::ThemedPointer;
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::shell::xdg::window::{Window, WindowConfigure, WindowHandler};
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_shm, delegate_xdg_shell, delegate_xdg_window, registry_handlers,
};
use tondo::{Application, InputEvent, Modifiers, PointerShape, Rect, WindowId, WindowRequests};
use wayland_client::globals::{registry_queue_init, GlobalList};
use wayland_client::protocol::wl_keyboard::WlKeyboard;
use wayland_client::protocol::wl_output::{Transform, WlOutput};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, EventQueue, QueueHandle};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1;
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;
use wayland_protocols::xdg::dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1;
use wayland_protocols::xdg::foreign::zv2::client::zxdg_exporter_v2::ZxdgExporterV2;
use wayland_protocols::xdg::foreign::zv2::client::zxdg_importer_v2::ZxdgImporterV2;

use super::activation::{bind_activation, startup_token};
use super::awake::bind_idle_inhibit;
use super::export::bind_exporter;
use super::icon::{bind_icons, Icons};
use super::input::WaylandKeymap;
use super::parent::{bind_dialogs, bind_importer};
use super::regions::bind_effects;
use super::scale::ScaleManagers;
use super::text_input::TextInput;
use super::toplevel::Toplevel;
use super::transfer::Transfers;
use crate::access::AccessEvent;
use crate::bus::Bus;
use crate::cursor::cursor_icon;
use crate::gpu::Gpu;
use crate::launch::Launches;
use crate::tray::TrayService;
use crate::RunError;

/// 连上了、开窗口必需的接口都有的合成器。还没碰应用：到这一步之前出的错，调用方可以换 X11 再试。
pub(crate) struct Session {
    connection: Connection,
    globals: GlobalList,
    event_queue: EventQueue<Client>,
    compositor: CompositorState,
    xdg_shell: XdgShell,
    shm: Shm,
}

pub(crate) fn connect() -> Result<Session, RunError> {
    let connection = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init::<Client>(&connection)?;
    let queue = event_queue.handle();
    Ok(Session {
        compositor: CompositorState::bind(&globals, &queue)?,
        xdg_shell: XdgShell::bind(&globals, &queue)?,
        shm: Shm::bind(&globals, &queue)?,
        connection,
        globals,
        event_queue,
    })
}

/// 跑应用，直到它窗口一个都不报、也没有托盘图标了（或者要退出）。空闲时阻塞在 Wayland 连接上，不定时醒。
pub(crate) fn run(
    session: Session,
    app: Box<dyn Application>,
    app_id: &str,
) -> Result<(), RunError> {
    let Session {
        connection,
        globals,
        event_queue,
        compositor,
        xdg_shell,
        shm,
    } = session;
    let queue = event_queue.handle();
    let mut event_loop = EventLoop::<Client>::try_new()?;
    WaylandSource::new(connection.clone(), event_queue)
        .insert(event_loop.handle())
        .map_err(|error| error.error)?;
    // 读屏软件的适配器在后台线程上收到的交回这里。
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
    })?;
    let mut client = Client {
        bus,
        tray: None,
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &queue),
        outputs: OutputState::new(&globals, &queue),
        compositor,
        xdg_shell,
        shm,
        scales: ScaleManagers::bind(&globals, &queue),
        effects: bind_effects(&globals, &queue),
        can_blur: false,
        importer: bind_importer(&globals, &queue),
        exporter: bind_exporter(&globals, &queue),
        dialogs: bind_dialogs(&globals, &queue),
        activation: bind_activation(&globals, &queue),
        icons: bind_icons(&globals, &queue),
        idle_inhibit: bind_idle_inhibit(&globals, &queue),
        startup_token: startup_token(),
        launches: Launches::default(),
        app,
        app_id: app_id.to_owned(),
        windows: Vec::new(),
        pointer: None,
        shown_cursor: None,
        pointer_window: None,
        keyboard: None,
        keyboard_window: None,
        modifiers: Modifiers::default(),
        keymap: WaylandKeymap::default(),
        repeat_info: RepeatInfo::Disable,
        repeating: None,
        last_press: None,
        press_serial: 0,
        text_input: TextInput::bind(&globals, &queue),
        transfers: Transfers::bind(&globals, &queue),
        access_events,
        gpu: Gpu::new(),
        loop_handle: event_loop.handle(),
        connection,
        queue,
        failure: None,
        exit: false,
    };
    // 别的线程叫醒：eventfd 只是写一下，几次叫醒在事件循环里合成一次。
    let (ping, woken) = make_ping().map_err(calloop::Error::from)?;
    event_loop
        .handle()
        .insert_source(woken, |(), &mut (), client| {
            client.app.woken();
        })
        .map_err(|error| error.error)?;
    client.app.set_waker(Arc::new(move || ping.ping()));
    client.sync_windows();
    while !client.exit {
        event_loop.dispatch(None, &mut client)?;
        // 合成器说我们用错了协议就断开连接，再也不来事件；事件源不报这一种，不看的话一直占满一个核空转。
        if let Some(broken) = client.connection.protocol_error() {
            return Err(broken.into());
        }
        client.after_event();
    }
    client.failure.map_or(Ok(()), Err)
}

pub(crate) struct Client {
    /// 会话总线上的事（系统设置、托盘、不让屏幕变黑）。
    pub(crate) bus: Bus,
    /// 托盘里的图标（应用报着时）。
    tray: Option<TrayService>,
    registry: RegistryState,
    pub(crate) seats: SeatState,
    pub(crate) outputs: OutputState,
    pub(crate) shm: Shm,
    pub(crate) compositor: CompositorState,
    pub(crate) xdg_shell: XdgShell,
    pub(crate) scales: ScaleManagers,
    pub(crate) effects: Option<ExtBackgroundEffectManagerV1>,
    /// 合成器说它会模糊窗口后面（绑上 `effects` 以后、配置窗口以前就说了，之后变了再说）。
    can_blur: bool,
    /// 导入别的程序导出的窗口（挂到它下面）；合成器不支持时没有。
    pub(crate) importer: Option<ZxdgImporterV2>,
    /// 把我们的窗口导出给别的连接当父窗口；合成器不支持时没有。
    pub(crate) exporter: Option<ZxdgExporterV2>,
    /// 告诉合成器哪些窗口是模态对话框；合成器不支持时没有（父窗口的输入照样自己挡）。
    pub(crate) dialogs: Option<XdgWmDialogV1>,
    /// 把窗口提到前面；合成器不支持时没有。
    pub(crate) activation: Option<ActivationState>,
    /// 给窗口设图标；合成器不支持时没有。
    pub(crate) icons: Option<Icons>,
    /// 不让屏幕变黑；合成器不支持时经 D-Bus。
    pub(crate) idle_inhibit: Option<ZwpIdleInhibitManagerV1>,
    /// 程序自己启动时的令牌，还没用在第一个窗口上。
    startup_token: Option<String>,
    /// 应用要开的别的程序，要过令牌的。
    pub(crate) launches: Launches,
    pub(crate) app: Box<dyn Application>,
    pub(crate) app_id: String,
    /// 开着的窗口，按建的先后。
    pub(crate) windows: Vec<Toplevel>,
    pub(crate) pointer: Option<ThemedPointer>,
    /// 已经让合成器显示的指针形状；`None` 表示要重新设。
    pub(crate) shown_cursor: Option<PointerShape>,
    /// 指针在哪个窗口（或它的弹出面）上。
    pub(crate) pointer_window: Option<WindowId>,
    pub(crate) keyboard: Option<WlKeyboard>,
    /// 键盘焦点在哪个窗口（或它的弹出面）上：按键交给它。
    pub(crate) keyboard_window: Option<WindowId>,
    pub(crate) modifiers: Modifiers,
    /// 键盘的布局表里要查的（快捷键换拉丁字母、按住重不重复）。
    pub(crate) keymap: WaylandKeymap,
    pub(crate) repeat_info: RepeatInfo,
    /// 按住、正在重复的键和它的定时器。
    pub(crate) repeating: Option<(KeyEvent, RegistrationToken)>,
    /// 最近一次按下的座位和序号：让窗口管理器拖窗口、改大小时要用。
    pub(crate) last_press: Option<(WlSeat, u32)>,
    /// 最近一次真的按下（指针或键）的序号：弹出面拿它抓输入。键盘进到面上的序号不行（菜单开着时就有一次），
    /// 有的合成器只认按下，不认的话子菜单一开就被收掉。
    pub(crate) press_serial: u32,
    pub(crate) text_input: TextInput,
    pub(crate) transfers: Transfers,
    /// 新窗口的读屏适配器往这里交事件。
    pub(crate) access_events: Sender<AccessEvent>,
    /// 用显卡画时的显卡、现在该用什么画。
    pub(crate) gpu: Gpu,
    pub(crate) loop_handle: LoopHandle<'static, Client>,
    pub(crate) connection: Connection,
    /// 帧回调要挂在被分发的那个队列上，否则永远等不到。
    pub(crate) queue: QueueHandle<Client>,
    /// 建不出窗口（共享内存不够）：退出，[`run`] 把它交回去。
    failure: Option<RunError>,
    exit: bool,
}

impl Client {
    pub(crate) fn index_of(&self, window: WindowId) -> Option<usize> {
        self.windows.iter().position(|top| top.id == window)
    }

    /// 表面是哪个窗口的：窗口本身，或者它的一块弹出面（第二个是弹出面的编号）。
    pub(crate) fn locate(&self, surface: &WlSurface) -> Option<(usize, Option<u64>)> {
        self.windows.iter().enumerate().find_map(|(index, top)| {
            if top.surface() == surface {
                return Some((index, None));
            }
            top.popups.id_of(surface).map(|popup| (index, Some(popup)))
        })
    }

    /// 照应用现在报的建、收窗口，标题、最小尺寸、窗口底、父窗口跟着改；窗口一个都不报、也没有托盘图标了就退出。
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
            self.pointer_window = self.pointer_window.filter(|id| *id != closed.id);
            self.keyboard_window = self.keyboard_window.filter(|id| *id != closed.id);
            drop(closed);
            self.gpu.release_unused();
        }
        let mut created = Vec::new();
        for spec in wanted {
            match self.windows.iter_mut().find(|top| top.id == spec.id) {
                Some(top) => top.update(spec),
                None => match Toplevel::create(self, spec) {
                    Ok(top) => {
                        // 启动时的令牌给第一个窗口：合成器凭它给焦点、结束启动时转圈的光标。
                        if let Some(token) = self.startup_token.take() {
                            self.activate(top.surface(), Some(token));
                        }
                        created.push(top.id);
                        self.windows.push(top);
                    }
                    Err(error) => {
                        self.failure = Some(error.into());
                        self.exit = true;
                    }
                },
            }
        }
        self.sync_parents();
        for index in 0..self.windows.len() {
            self.sync_icon(index);
            self.sync_activation(index);
            self.sync_resize(index);
            self.sync_keep_awake(index);
            self.sync_export(index);
        }
        // 新窗口这时才第一次提交：合成器按这次提交时的样子（有没有父窗口）定它悬浮还是平铺、给多大，
        // 挂父窗口要在这之前。
        for top in self.windows.iter().filter(|top| created.contains(&top.id)) {
            top.surface().commit();
        }
    }

    /// 合成器会不会模糊变了（用户开关了它的特效）：配置过的窗口告诉应用，还没配置的等配置时一起说。
    pub(crate) fn blur_changed(&mut self, can_blur: bool) {
        self.can_blur = can_blur;
        let told: Vec<_> = self
            .windows
            .iter_mut()
            .filter_map(|top| Some((top.id, top.blur_changed(can_blur)?)))
            .collect();
        for (id, state) in told {
            self.dispatch_input(id, InputEvent::WindowState(state));
        }
    }

    /// 把一个输入交给窗口 `window`，执行它要窗口做的事，再把它要的交回去（拖放时要看能不能放）。
    /// 已经收掉的窗口（合成器、定时、管道里还排着给它的事）不交。画留给这次醒来最后的
    /// [`Self::after_event`]。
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
        self.transfer_requests(window, requests);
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

    /// 事件循环醒来一次、这次的事（合成器的一批事件、定时、叫醒）都处理完：照应用报的建、收窗口，输入法、
    /// 指针形状跟上，各窗口要画的画、定时跟上（应用状态是共用的，一个窗口里的输入可能让别的窗口也要画）。
    /// 不在每件事后面做：合成器常把缩放和新尺寸放在同一批里发，逐件做会先按旧尺寸整窗多画一帧。
    pub(crate) fn after_event(&mut self) {
        self.sync_active();
        self.sync_windows();
        crate::tray::sync(&mut self.tray, self.app.tray(), &self.bus, &self.app_id);
        self.sync_window_requests();
        self.sync_launches();
        self.sync_clipboard_writes();
        self.sync_text_input();
        self.refresh_pointer_shape();
        // 一个窗口画的时候可能重新描述了所有窗口：已经看过的窗口也许又要画了，从头再看（每个窗口这一次
        // 最多画一帧：没交出去的帧由重试定时接着画，不在这里打转）。
        let mut drawn = vec![false; self.windows.len()];
        while let Some(index) =
            (0..self.windows.len()).find(|&index| !drawn[index] && self.wants_redraw(index))
        {
            drawn[index] = true;
            self.draw(index);
        }
        for index in 0..self.windows.len() {
            self.sync_wakeup(index);
        }
        self.sync_accessibility();
    }

    /// 配置好了，尺寸变了（不等帧回调），或者没在等帧回调、应用要画（或者定时到了、弹出面刚配置好，不管
    /// 应用说要不要）。
    fn wants_redraw(&self, index: usize) -> bool {
        let top = &self.windows[index];
        let ready = !top.frame_pending && (top.woken || self.app.wants_frame(top.id));
        top.configured && (top.resized || ready)
    }

    /// 让事件循环在窗口 `index` 要求的时刻醒来；时刻变了就换掉原来的定时器。
    pub(crate) fn sync_wakeup(&mut self, index: usize) {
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
                    TimeoutAction::Drop
                });
        if let Ok(token) = inserted {
            self.windows[index].wakeup = Some((at, token));
        }
    }

    /// 输入法跟着它进了的那个窗口：那里聚焦的输入框里的光标（换成表面上的逻辑像素）。
    pub(crate) fn sync_text_input(&mut self) {
        let cursor = self.text_input.window().and_then(|window| {
            let top = &self.windows[self.index_of(window)?];
            let rect = self.app.text_cursor(window)?;
            let factor = top.scaling.factor();
            let margin = top.margin;
            let to_logical = |value: i32| (f64::from(value) / factor).round() as i32;
            Some(Rect::new(
                to_logical(rect.x + margin),
                to_logical(rect.y + margin),
                to_logical(rect.width).max(1),
                to_logical(rect.height).max(1),
            ))
        });
        self.text_input.sync(cursor);
    }

    /// 指针所在窗口要的形状；在外框上时是改大小的箭头。
    pub(crate) fn refresh_pointer_shape(&mut self) {
        let Some(pointer) = &self.pointer else {
            return;
        };
        let Some(top) = self
            .pointer_window
            .and_then(|window| self.windows.iter().find(|top| top.id == window))
        else {
            return;
        };
        let shape = match top.frame_edge {
            Some(edge) => edge.pointer_shape(),
            None => self.app.pointer_shape(top.id),
        };
        if self.shown_cursor == Some(shape) {
            return;
        }
        let shown = match cursor_icon(shape) {
            Some(icon) => pointer.set_cursor(&self.connection, icon),
            None => pointer.hide_cursor(),
        };
        // 设不上（主题里没有这个名字、合成器拒了）就留着原来的光标，下次指针动时再试；不算错。
        if shown.is_ok() {
            self.shown_cursor = Some(shape);
        }
    }
}

impl CompositorHandler for Client {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        factor: i32,
    ) {
        if let Some((index, None)) = self.locate(surface) {
            self.windows[index].scaling.set_integer(factor);
            self.resized(index);
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        if let Some((index, _)) = self.locate(surface) {
            self.windows[index].frame_pending = false;
        }
    }

    /// 窗口进到一块屏幕上（跨两块时算最后进的那块）。
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        output: &WlOutput,
    ) {
        if let Some((index, None)) = self.locate(surface) {
            self.windows[index].entered = Some(output.clone());
            self.tell_screen(index);
        }
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl WindowHandler for Client {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window) {
        let Some(id) = self
            .windows
            .iter()
            .find(|top| top.window == *window)
            .map(|top| top.id)
        else {
            return;
        };
        self.dispatch_input(id, InputEvent::CloseRequested);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        let Some(index) = self.windows.iter().position(|top| top.window == *window) else {
            return;
        };
        if let Some(state) = self.windows[index].configure(&configure, self.can_blur) {
            let id = self.windows[index].id;
            self.dispatch_input(id, InputEvent::WindowState(state));
        }
        self.resized(index);
    }
}

impl OutputHandler for Client {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    /// 屏幕换了分辨率、缩放：在这块屏幕上的窗口告诉应用。
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        for index in 0..self.windows.len() {
            if self.windows[index].entered.as_ref() == Some(&output) {
                self.tell_screen(index);
            }
        }
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl ShmHandler for Client {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Client {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(Client);
delegate_output!(Client);
delegate_shm!(Client);
delegate_seat!(Client);
delegate_pointer!(Client);
delegate_xdg_shell!(Client);
delegate_xdg_window!(Client);
delegate_registry!(Client);
