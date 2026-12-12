use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, LoopHandle, RegistrationToken};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::pointer::{CursorIcon, ThemedPointer};
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::shell::xdg::window::{
    Window, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::shell::xdg::{XdgShell, XdgSurface};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window, registry_handlers,
};
use tondo::{
    Application, Backdrop, Canvas, Color, Damage, FrameContext, FrameStyle, InputEvent, Modifiers,
    PointerShape, Rect, Size, WindowRequests,
};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_keyboard::WlKeyboard;
use wayland_client::protocol::wl_output::{Transform, WlOutput};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;

use crate::decoration::{resize_cursor, Decoration, Zone, RESIZE_REACH};
use crate::popups::Popups;
use crate::present::{Decorated, PresentError, Presenter};
use crate::regions::{SurfaceGeometry, SurfaceRegions};
use crate::scale::Scaling;
use crate::text_input::TextInput;
use crate::transfer::Transfers;
use crate::RunError;

/// 有改动要画、但这一帧什么都没交出去（缓冲区都被合成器压着，或者动画这一帧没有看得见的
/// 变化）时，隔这么久再试：没交东西就等不到合成器的帧回调。
const RETRY_DELAY: Duration = Duration::from_millis(8);

/// 开一个窗口跑应用，直到窗口关掉。空闲时阻塞在 Wayland 连接上，不定时醒。
pub fn run(app: Box<dyn Application>, title: &str, app_id: &str) -> Result<(), RunError> {
    let connection = Connection::connect_to_env()?;
    let (globals, event_queue) = registry_queue_init::<WindowState>(&connection)?;
    let queue = event_queue.handle();
    let mut event_loop = EventLoop::<WindowState>::try_new()?;
    WaylandSource::new(connection.clone(), event_queue)
        .insert(event_loop.handle())
        .map_err(|error| error.error)?;

    let compositor = CompositorState::bind(&globals, &queue)?;
    let xdg_shell = XdgShell::bind(&globals, &queue)?;
    let shm = Shm::bind(&globals, &queue)?;
    let surface = compositor.create_surface(&queue);
    let scaling = Scaling::bind(&globals, &queue, &surface);
    let regions = SurfaceRegions::bind(&globals, &queue, &surface);
    let window = xdg_shell.create_window(surface, WindowDecorations::RequestClient, &queue);
    window.set_title(title);
    window.set_app_id(app_id);
    window.set_min_size(Some((640, 420)));
    window.commit();

    let mut state = WindowState {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &queue),
        outputs: OutputState::new(&globals, &queue),
        presenter: Presenter::new(&shm)?,
        shm,
        compositor,
        xdg_shell,
        window,
        app,
        canvas: Canvas::new(1, 1),
        scaling,
        regions,
        decoration: Decoration::new(),
        margin: 0,
        frame_colors: None,
        configured: false,
        frame_pending: false,
        retry_armed: false,
        woken: false,
        wakeup: None,
        previous_frame: Duration::ZERO,
        pointer: None,
        shown_cursor: None,
        pointer_in_content: false,
        content_grab: false,
        frame_edge: None,
        keyboard: None,
        modifiers: Modifiers::default(),
        last_press: None,
        text_input: TextInput::bind(&globals, &queue),
        transfers: Transfers::bind(&globals, &queue),
        popups: Popups::default(),
        loop_handle: event_loop.handle(),
        connection,
        queue,
        exit: false,
    };
    while !state.exit {
        event_loop.dispatch(None, &mut state)?;
    }
    Ok(())
}

pub(crate) struct WindowState {
    registry: RegistryState,
    pub(crate) seats: SeatState,
    outputs: OutputState,
    pub(crate) shm: Shm,
    pub(crate) compositor: CompositorState,
    pub(crate) xdg_shell: XdgShell,
    window: Window,
    pub(crate) app: Box<dyn Application>,
    canvas: Canvas,
    presenter: Presenter,
    pub(crate) scaling: Scaling,
    regions: SurfaceRegions,
    pub(crate) decoration: Decoration,
    /// 外框的物理宽度（内容离表面左上角多远）；不画外框时是 0。
    pub(crate) margin: i32,
    /// 上一帧外框用的边框色、阴影色：变了要整面重拷。
    frame_colors: Option<(Color, Color)>,
    configured: bool,
    /// 交了一帧、合成器的帧回调还没来：这时不画，免得一个显示周期里画好几遍。
    frame_pending: bool,
    retry_armed: bool,
    /// 按应用要求定好的唤醒时刻。
    wakeup: Option<(Instant, RegistrationToken)>,
    /// 定时器到点了：下一次有机会就画一帧，不管应用说要不要。应用不用自己看钟判断到没到点。
    woken: bool,
    previous_frame: Duration,
    pub(crate) pointer: Option<ThemedPointer>,
    /// 已经让合成器显示的指针形状；`None` 表示要重新设。
    pub(crate) shown_cursor: Option<CursorIcon>,
    /// 指针在内容里（不在外框上）：离开内容时要告诉应用一次。
    pub(crate) pointer_in_content: bool,
    /// 在内容里按下、还没松开。
    pub(crate) content_grab: bool,
    /// 指针在外框的哪条边上（显示改大小的箭头、按下就拖这条边）。
    pub(crate) frame_edge: Option<ResizeEdge>,
    pub(crate) keyboard: Option<WlKeyboard>,
    pub(crate) modifiers: Modifiers,
    /// 最近一次按下的座位和序号：让窗口管理器拖窗口时要用。
    pub(crate) last_press: Option<(WlSeat, u32)>,
    pub(crate) text_input: TextInput,
    pub(crate) transfers: Transfers,
    pub(crate) popups: Popups,
    pub(crate) loop_handle: LoopHandle<'static, WindowState>,
    connection: Connection,
    /// 帧回调要挂在被分发的那个队列上，否则永远等不到。
    pub(crate) queue: QueueHandle<WindowState>,
    exit: bool,
}

impl WindowState {
    pub(crate) fn surface(&self) -> &WlSurface {
        self.window.wl_surface()
    }

    pub(crate) fn window_xdg_surface(
        &self,
    ) -> &wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface {
        self.window.xdg_surface()
    }

    /// 不管应用说要不要帧，下一次有机会就画（定时到了、弹出面刚配置好）。
    pub(crate) fn force_redraw(&mut self) {
        self.woken = true;
        self.request_redraw();
    }

    /// 把一个输入交给应用，执行它要窗口做的事，再把它要的交回去（拖放时要看能不能放）。一批输入都
    /// 交完后再调用 [`Self::after_input`]。
    pub(crate) fn dispatch_input(&mut self, event: InputEvent) -> WindowRequests {
        let mut requests = WindowRequests::default();
        self.app.input(event, &mut requests);
        if requests.close {
            self.exit = true;
        }
        if requests.begin_move {
            if let Some((seat, serial)) = &self.last_press {
                self.window.move_(seat, *serial);
            }
        }
        self.transfer_requests(&mut requests);
        requests
    }

    pub(crate) fn after_input(&mut self) {
        self.sync_text_input();
        self.refresh_pointer_shape();
        self.request_redraw();
        self.sync_wakeup();
    }

    /// 让事件循环在应用要求的时刻醒来；时刻变了就换掉原来的定时器。
    fn sync_wakeup(&mut self) {
        let wanted = self.app.next_wakeup();
        if self.wakeup.as_ref().map(|(at, _)| *at) == wanted {
            return;
        }
        if let Some((_, token)) = self.wakeup.take() {
            self.loop_handle.remove(token);
        }
        let Some(at) = wanted else {
            return;
        };
        let inserted = self
            .loop_handle
            .insert_source(Timer::from_deadline(at), |_, _, state| {
                state.wakeup = None;
                state.force_redraw();
                state.sync_wakeup();
                TimeoutAction::Drop
            });
        if let Ok(token) = inserted {
            self.wakeup = Some((at, token));
        }
    }

    pub(crate) fn sync_text_input(&mut self) {
        let factor = self.scaling.factor();
        let margin = self.margin;
        let cursor = self.app.text_cursor().map(|rect| {
            let to_logical = |value: i32| (f64::from(value) / factor).round() as i32;
            Rect::new(
                to_logical(rect.x + margin),
                to_logical(rect.y + margin),
                to_logical(rect.width).max(1),
                to_logical(rect.height).max(1),
            )
        });
        self.text_input.sync(cursor);
    }

    fn refresh_pointer_shape(&mut self) {
        let Some(pointer) = &self.pointer else {
            return;
        };
        let icon = match self.frame_edge {
            Some(edge) => resize_cursor(edge),
            None => match self.app.pointer_shape() {
                PointerShape::Default => CursorIcon::Default,
                PointerShape::Text => CursorIcon::Text,
                PointerShape::Pointer => CursorIcon::Pointer,
                PointerShape::ColumnResize => CursorIcon::ColResize,
                PointerShape::RowResize => CursorIcon::RowResize,
            },
        };
        if self.shown_cursor == Some(icon) {
            return;
        }
        if pointer.set_cursor(&self.connection, icon).is_ok() {
            self.shown_cursor = Some(icon);
        }
    }

    /// 指针（表面上的逻辑坐标）落在内容里还是外框上。
    pub(crate) fn zone(&self, position: (f64, f64)) -> Zone {
        self.decoration.zone(
            position,
            self.scaling.logical_size(),
            self.scaling.factor(),
            self.margin,
        )
    }

    /// 按住外框的一条边：交给合成器拖着改大小。
    pub(crate) fn begin_resize(&self, edge: ResizeEdge) {
        if let Some((seat, serial)) = &self.last_press {
            self.window.resize(seat, *serial, edge);
        }
    }

    fn request_redraw(&mut self) {
        if self.configured && !self.frame_pending && (self.woken || self.app.wants_frame()) {
            self.draw();
        }
    }

    /// 尺寸、缩放或外框变了。不等帧回调马上画：合成器在等新尺寸的画面。
    ///
    /// 表面 = 内容 + 四周的外框。分数缩放下缓冲区按「表面逻辑尺寸 × 缩放」取整，外框按自己的
    /// 逻辑宽度取整，剩下的给内容：三者凑得严丝合缝，合成器不必再缩放一次（会发虚）。
    pub(crate) fn resized(&mut self) {
        let margin = self.decoration.margin();
        let (width, height) = self.scaling.logical_size();
        let surface = (width + 2 * margin, height + 2 * margin);
        self.margin = self.scaling.to_physical(margin) as i32;
        let content = Size {
            width: self.scaling.to_physical(surface.0) - 2 * self.margin as u32,
            height: self.scaling.to_physical(surface.1) - 2 * self.margin as u32,
        };
        self.canvas.resize(content.width, content.height);
        self.scaling.apply_to(self.window.wl_surface(), surface);
        self.window
            .set_window_geometry(margin, margin, width, height);
        self.app.configure(content, self.scaling.factor());
        if self.configured {
            self.draw();
        }
    }

    /// 按应用当前的外框样子建好外框、定好颜色；外框换了就让交画面整面重拷。
    fn refresh_frame(&mut self) -> FrameStyle {
        let style = self.app.frame_style();
        let content = Size {
            width: self.canvas.width(),
            height: self.canvas.height(),
        };
        let rebuilt = self
            .decoration
            .rebuild(content, self.margin, self.scaling.factor(), &style);
        let colors = self.decoration.colors(&style);
        if rebuilt || self.frame_colors != Some(colors) {
            self.frame_colors = Some(colors);
            self.presenter.invalidate();
        }
        style
    }

    /// 画一帧：先窗口、再每块弹出面，都交上去以后一起提交。一帧只挂一个帧回调：每个面各挂一个的话，
    /// 同一次刷新里回来好几个，每个都会再画一遍（一次刷新画好几帧，白费）。
    fn draw(&mut self) {
        self.woken = false;
        let started = Instant::now();
        let mut damage = Damage::default();
        let frame = FrameContext {
            now: started,
            previous_frame: self.previous_frame,
        };
        self.app.paint(frame, &mut self.canvas, &mut damage);
        self.sync_popups();
        let window = self.present_window(&damage);
        let popups = self.present_popups();
        match window.as_ref().or(popups.first()) {
            Some(surface) => {
                surface.frame(&self.queue, surface.clone());
                self.frame_pending = true;
            }
            // 有改动却什么都没交出去（缓冲区都被压着、弹出面还没配置好）：等不到帧回调，隔一会儿再试。
            None if self.app.wants_frame() => self.arm_retry(),
            None => {}
        }
        for surface in window.iter().chain(&popups) {
            surface.commit();
        }
        if window.is_some() {
            self.previous_frame = started.elapsed();
        }
        self.sync_text_input();
        self.sync_wakeup();
    }

    /// 窗口变了的区域交给合成器（还没提交）。没变、交不出去时返回 `None`。
    fn present_window(&mut self, damage: &Damage) -> Option<WlSurface> {
        let style = self.refresh_frame();
        if damage.is_empty() && !self.presenter.has_unsent() {
            return None;
        }
        let surface = self.window.wl_surface().clone();
        let wanted = self.app.backdrop();
        let geometry = SurfaceGeometry {
            margin: self.decoration.margin(),
            content: self.scaling.logical_size(),
            corner: self.decoration.corner(&style),
            input_reach: RESIZE_REACH,
        };
        self.regions
            .apply(wanted, geometry, &surface, &self.compositor);
        // 有外框时表面上有透明的阴影和圆角，不管应用的窗口底是什么都要带透明通道的格式。
        let pixels = if self.decoration.frame().is_some() {
            Backdrop::Translucent
        } else {
            wanted
        };
        self.presenter
            .prepare(pixels, self.shm.formats(), self.canvas.bounds());
        let (border, shadow) = self
            .frame_colors
            .unwrap_or((Color::TRANSPARENT, Color::TRANSPARENT));
        let decorated = self.decoration.frame().map(|frame| Decorated {
            frame,
            border,
            shadow,
        });
        match self
            .presenter
            .present(&self.canvas, damage, &surface, decorated)
        {
            Ok(()) => Some(surface),
            Err(PresentError::AllBuffersBusy) => None,
            Err(PresentError::Shm(message)) => {
                eprintln!("交画面给合成器失败：{message}");
                None
            }
        }
    }

    fn arm_retry(&mut self) {
        if self.retry_armed {
            return;
        }
        self.retry_armed = true;
        let timer = Timer::from_duration(RETRY_DELAY);
        let inserted = self.loop_handle.insert_source(timer, |_, _, state| {
            state.retry_armed = false;
            // 等着的这段时间里别的面交了画面、挂了帧回调：等它回来再画，不在两次刷新之间多画一帧。
            if !state.frame_pending {
                state.draw();
            }
            TimeoutAction::Drop
        });
        if inserted.is_err() {
            self.retry_armed = false;
        }
    }
}

impl CompositorHandler for WindowState {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        factor: i32,
    ) {
        self.scaling.set_integer(factor);
        self.resized();
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.frame_pending = false;
        self.request_redraw();
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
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

impl WindowHandler for WindowState {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        let (width, height) = self.scaling.logical_size();
        let width = configure.new_size.0.map_or(width, |value| value.get());
        let height = configure.new_size.1.map_or(height, |value| value.get());
        self.scaling.set_logical_size((width, height));
        self.decoration.configure(&configure);
        self.configured = true;
        self.resized();
    }
}

impl OutputHandler for WindowState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl ShmHandler for WindowState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for WindowState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(WindowState);
delegate_output!(WindowState);
delegate_shm!(WindowState);
delegate_seat!(WindowState);
delegate_keyboard!(WindowState);
delegate_pointer!(WindowState);
delegate_xdg_shell!(WindowState);
delegate_xdg_window!(WindowState);
delegate_registry!(WindowState);
