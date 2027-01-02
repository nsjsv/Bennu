//! 一个窗口：xdg 窗口、画布、交画面、缩放、外框、窗口底的几块区域、帧回调、定时、弹出面。

use std::time::{Duration, Instant};

use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::RegistrationToken;
use smithay_client_toolkit::reexports::csd_frame::WindowManagerCapabilities;
use smithay_client_toolkit::shell::xdg::window::{Window, WindowConfigure, WindowDecorations};
use smithay_client_toolkit::shell::xdg::XdgSurface;
use smithay_client_toolkit::shell::WaylandSurface;
use tondo::{
    Activation, Backdrop, Color, Damage, Decorated, FrameContext, FrameStyle, InputEvent, Rect,
    Rendering, Resize, Screen, Size, WindowAction, WindowId, WindowState,
};
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;

use super::awake::KeepAwake;
use super::export::ExportLink;
use super::output::{Broken, Output, Presented};
use super::parent::ParentLink;
use super::popups::Popups;
use super::regions::{SurfaceGeometry, SurfaceRegions};
use super::scale::Scaling;
use super::window::Client;
use crate::decoration::{Decoration, Edge, Look, Zone, RESIZE_REACH};
use crate::motion::{self, Motion};
use crate::wakeup::Armed;

/// 有改动要画、但这一帧什么都没交出去（缓冲区都被合成器压着）时，隔这么久再试。
const RETRY_DELAY: Duration = Duration::from_millis(8);
/// 换过大小以后隔这么久丢掉旧大小的缓冲区。
const TIDY_DELAY: Duration = Duration::from_secs(1);

/// 字段的先后就是收的先后：弹出面、缩放和区域这些挂在窗口的面上的对象先收，窗口（和它的面）最后。
pub(crate) struct Toplevel {
    pub(crate) id: WindowId,
    /// 读屏软件的适配器；读屏软件连着、要过树以后 `access_active`。
    pub(crate) access: accesskit_unix::Adapter,
    pub(crate) access_active: bool,
    pub(crate) popups: Popups,
    pub(crate) scaling: Scaling,
    regions: SurfaceRegions,
    /// 画布和交画面的：要在窗口（它的面）之前收。
    pub(crate) output: Output,
    pub(crate) spec: tondo::Window,
    decoration: Decoration,
    /// 外框的物理宽度（内容离表面左上角多远）；不画外框时是 0。
    pub(crate) margin: i32,
    /// 上一帧外框的样子，和用的边框色、阴影色：变了要整面重拷。
    frame_style: FrameStyle,
    frame_colors: Option<(Color, Color)>,
    pub(crate) configured: bool,
    /// 交了一帧，帧回调挂在哪块面上（窗口的，或者它的一块弹出面）；来了就是 `None`。
    pub(crate) frame_on: Option<WlSurface>,
    retry: Option<RegistrationToken>,
    /// 换过大小：过一会儿丢掉旧大小的缓冲区。
    tidying: Option<RegistrationToken>,
    /// 智能模式：大片在动得多不多，和换回 CPU 的定时。
    motion: Motion,
    calming: Option<RegistrationToken>,
    /// 按应用要求定好的唤醒时刻。
    pub(crate) wakeup: Armed,
    /// 定时器到点了、弹出面刚配置好：下一次有机会就画一帧，不管应用说要不要。
    pub(crate) woken: bool,
    /// 尺寸、缩放或外框变了，还没按新的画：合成器在等新尺寸的画面，这次醒来最后就画，不等帧回调。
    pub(crate) resized: bool,
    previous_frame: Duration,
    /// 指针在内容里（不在外框上）：离开内容时要告诉应用一次。
    pub(crate) pointer_in_content: bool,
    /// 在内容里按下、还没松开。
    pub(crate) content_grab: bool,
    /// 上次告诉应用的窗口状态。
    state: Option<WindowState>,
    /// 合成器说它是当前窗口。
    current: bool,
    /// 做过的最近一次「提到前面」。
    pub(crate) activated: Option<Activation>,
    /// 做过（或者开窗时就照着开）的最近一次「改成这么大」。
    resized_to: Option<Resize>,
    /// 合成器说屏幕上能放多大的窗口；没说（老的合成器、大小由它定）是 `None`。
    room: Option<(u32, u32)>,
    /// 最近一次进到的屏幕，和告诉过应用的那块屏幕的样子。
    pub(crate) entered: Option<WlOutput>,
    screen_told: Option<Screen>,
    /// 设上的图标。
    pub(crate) icon_set: Option<tondo::Image>,
    /// 拿着的「别黑屏」：要在表面之前收。
    pub(crate) awake: Option<KeepAwake>,
    /// 指针在外框的哪条边上（显示改大小的箭头、按下就拖这条边）。
    pub(crate) frame_edge: Option<Edge>,
    /// 挂着的父窗口：导入的别的程序的窗口要在窗口之前销毁。
    pub(crate) parent: ParentLink,
    /// 导出的句柄（要导出时）：也要在窗口之前销毁。
    pub(crate) export: ExportLink,
    pub(crate) window: Window,
}

impl Toplevel {
    pub(crate) fn create(client: &Client, spec: tondo::Window) -> Self {
        let queue = &client.queue;
        let surface = client.compositor.create_surface(queue);
        // 带着「改成这么大」开的窗口按它开，这一次就算做过了。
        let size = spec.resize.as_ref().map_or(spec.size, Resize::size);
        let initial_resize = spec.resize.clone();
        let scaling = Scaling::new(&client.scales, queue, &surface, spec.id, size);
        let regions = SurfaceRegions::new(client.effects.as_ref(), queue, &surface);
        let window =
            client
                .xdg_shell
                .create_window(surface, WindowDecorations::RequestClient, queue);
        window.set_title(spec.title.as_str());
        window.set_app_id(client.app_id.as_str());
        window.set_min_size(Some(spec.min_size));
        if spec.fullscreen {
            window.set_fullscreen(None);
        }
        // 第一次提交由建窗的地方在挂好父窗口以后做（`Client::sync_windows`）。
        Self {
            id: spec.id,
            access: crate::access::adapter(spec.id, client.access_events.clone()),
            access_active: false,
            popups: Popups::default(),
            scaling,
            regions,
            output: Output::shm(&client.shm, (1, 1)),
            spec,
            decoration: Decoration::new(Look::Shadowed),
            margin: 0,
            frame_style: FrameStyle::default(),
            frame_colors: None,
            configured: false,
            frame_on: None,
            retry: None,
            tidying: None,
            motion: Motion::default(),
            calming: None,
            wakeup: None,
            woken: false,
            resized: false,
            previous_frame: Duration::ZERO,
            pointer_in_content: false,
            content_grab: false,
            state: None,
            current: false,
            activated: None,
            resized_to: initial_resize,
            room: None,
            entered: None,
            screen_told: None,
            icon_set: None,
            awake: None,
            frame_edge: None,
            parent: ParentLink::default(),
            export: ExportLink::default(),
            window,
        }
    }

    /// 应用改了标题、最小尺寸、窗口底、全屏（父窗口在 [`Client::sync_parents`] 里跟上）。
    pub(crate) fn update(&mut self, spec: tondo::Window) {
        if spec.title != self.spec.title {
            self.window.set_title(spec.title.as_str());
        }
        if spec.min_size != self.spec.min_size {
            self.window.set_min_size(Some(spec.min_size));
        }
        match (spec.fullscreen, self.spec.fullscreen) {
            (true, false) => self.window.set_fullscreen(None),
            (false, true) => self.window.unset_fullscreen(),
            _ => {}
        }
        self.spec = spec;
    }

    /// 合成器配置了窗口：大小、最大化平铺（不画外框）。窗口状态变了的话返回新的，要告诉应用。用没用着
    /// 不在这里定（[`Client::sync_active`]），照上次的。
    pub(crate) fn configure(
        &mut self,
        configure: &WindowConfigure,
        can_blur: bool,
    ) -> Option<WindowState> {
        self.room = configure.suggested_bounds;
        let (width, height) = self.own_size(self.scaling.logical_size());
        let width = configure.new_size.0.map_or(width, |value| value.get());
        let height = configure.new_size.1.map_or(height, |value| value.get());
        self.scaling.set_logical_size((width, height));
        let tiled = configure.is_tiled_left()
            || configure.is_tiled_right()
            || configure.is_tiled_top()
            || configure.is_tiled_bottom();
        let bare = configure.is_maximized() || configure.is_fullscreen() || tiled;
        self.current = configure.is_activated();
        let active = self.state.is_some_and(|state| state.active);
        self.decoration.configure(bare, active);
        self.configured = true;
        let can = |capability| configure.capabilities.contains(capability);
        let state = WindowState {
            maximized: configure.is_maximized(),
            fullscreen: configure.is_fullscreen(),
            tiled,
            active,
            can_maximize: can(WindowManagerCapabilities::MAXIMIZE),
            can_minimize: can(WindowManagerCapabilities::MINIMIZE),
            can_fullscreen: can(WindowManagerCapabilities::FULLSCREEN),
            has_menu: can(WindowManagerCapabilities::WINDOW_MENU),
            composited: true,
            can_blur,
        };
        (self.state.replace(state) != Some(state)).then_some(state)
    }

    /// 大小由我们定时真用多大：不比屏幕上能放的大（小屏、高缩放的笔记本上，默认的大小会伸到屏幕外面），
    /// 不比最小的小。
    fn own_size(&self, (width, height): (u32, u32)) -> (u32, u32) {
        let (room_width, room_height) = self.room.unwrap_or((u32::MAX, u32::MAX));
        let (min_width, min_height) = self.spec.min_size;
        (
            width.min(room_width).max(min_width),
            height.min(room_height).max(min_height),
        )
    }

    /// 用着、不用了：配置过的窗口的新状态；没变是 `None`。
    fn active_changed(&mut self, active: bool) -> Option<WindowState> {
        let state = self.state.as_mut().filter(|state| state.active != active)?;
        state.active = active;
        let bare = state.maximized || state.fullscreen || state.tiled;
        self.decoration.configure(bare, active);
        Some(*state)
    }

    /// 合成器会不会模糊变了：配置过的窗口的新状态。
    pub(crate) fn blur_changed(&mut self, can_blur: bool) -> Option<WindowState> {
        let state = self.state.as_mut()?;
        state.can_blur = can_blur;
        Some(*state)
    }

    /// 收窗口时要从事件循环里拿掉的定时器。
    pub(crate) fn timers(&self) -> impl Iterator<Item = RegistrationToken> + '_ {
        self.wakeup
            .map(|(_, token)| token)
            .into_iter()
            .chain(self.retry)
            .chain(self.tidying)
            .chain(self.calming)
    }

    /// 窗口底现在真画成哪种。
    fn backdrop(&self) -> Backdrop {
        self.spec.backdrop.shown(self.state.unwrap_or_default())
    }

    pub(crate) fn surface(&self) -> &WlSurface {
        self.window.wl_surface()
    }

    /// 窗口和弹出面画好的都交出去了，没有欠着的。
    fn all_handed_over(&self) -> bool {
        !self.woken && !self.output.has_unsent() && self.popups.all_handed_over()
    }

    /// 交了的那一帧还没回调：这时不画，免得一个显示周期里画好几遍。挂着回调的弹出面收掉了就不等了，它的
    /// 回调不会再来（菜单正淡入时在外面点一下，合成器马上收掉它），再等下去窗口再也不画。
    pub(crate) fn frame_pending(&self) -> bool {
        self.frame_on.as_ref().is_some_and(|surface| {
            surface == self.surface() || self.popups.id_of(surface).is_some()
        })
    }

    pub(crate) fn xdg_surface(
        &self,
    ) -> &wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface {
        self.window.xdg_surface()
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
}

impl Client {
    /// 哪个窗口用着变了的告诉应用。按键盘在哪算，不按合成器说的「当前窗口」：换到别的工作区时有的合成器
    /// 只把键盘拿走，不收回「当前窗口」，应用会以为用户还看着它。没有键盘的机器才听合成器的。
    ///
    /// 一批事件处理完才算：弹出面抓输入时键盘先离开窗口、再到弹出面上，中间那一下不算不用了。
    pub(crate) fn sync_active(&mut self) {
        let has_keyboard = self.keyboard.is_some();
        let keyboard_window = self.keyboard_window;
        let changed: Vec<_> = self
            .windows
            .iter_mut()
            .filter_map(|top| {
                let active = match has_keyboard {
                    true => keyboard_window == Some(top.id),
                    false => top.current,
                };
                Some((top.id, top.active_changed(active)?))
            })
            .collect();
        for (id, state) in changed {
            self.dispatch_input(id, InputEvent::WindowState(state));
        }
    }

    /// 尺寸、缩放或外框变了。画留到这次醒来最后（[`Client::after_event`]）、不等帧回调：合成器常把缩放和
    /// 新尺寸放在同一批里发，在这里就画会先按旧尺寸整窗白画一帧。
    ///
    /// 表面 = 内容 + 四周的外框。分数缩放下缓冲区按「表面逻辑尺寸 × 缩放」取整，外框按自己的
    /// 逻辑宽度取整，剩下的给内容：三者凑得严丝合缝，合成器不必再缩放一次（会发虚）。
    pub(crate) fn resized(&mut self, index: usize) {
        let top = &mut self.windows[index];
        let margin = top.decoration.margin();
        let (width, height) = top.scaling.logical_size();
        let surface = (width + 2 * margin, height + 2 * margin);
        top.margin = top.scaling.to_physical(margin) as i32;
        let content = Size {
            width: top.scaling.to_physical(surface.0) - 2 * top.margin as u32,
            height: top.scaling.to_physical(surface.1) - 2 * top.margin as u32,
        };
        top.output.resize(content.width, content.height);
        top.scaling.apply_to(top.window.wl_surface(), surface);
        top.window
            .set_window_geometry(margin, margin, width, height);
        top.resized = true;
        let (id, factor) = (top.id, top.scaling.factor());
        self.app.configure(id, content, factor);
        // 缩放变了，屏幕按物理像素算的样子也变了。
        self.tell_screen(index);
    }

    /// 窗口 `index` 所在的屏幕（最近一次进到的那块）变了样子的话告诉应用：物理像素按合成器的逻辑大小乘窗口
    /// 的缩放（转了九十度的屏幕逻辑大小已经是转过的），没有逻辑大小时用当前的显示模式。合成器还没说窗口在哪块
    /// 屏幕上、那块屏幕的信息还没到时不说。
    pub(crate) fn tell_screen(&mut self, index: usize) {
        let top = &self.windows[index];
        let Some(info) = top
            .entered
            .as_ref()
            .and_then(|output| self.outputs.info(output))
        else {
            return;
        };
        let factor = top.scaling.factor();
        let scaled = |value: i32| (f64::from(value) * factor).round() as u32;
        let pixels = match info.logical_size {
            Some((width, height)) => Some((scaled(width), scaled(height))),
            None => info
                .modes
                .iter()
                .find(|mode| mode.current)
                .map(|mode| (mode.dimensions.0 as u32, mode.dimensions.1 as u32)),
        };
        let Some(pixels) = pixels else {
            return;
        };
        let screen = Screen {
            pixels,
            scale: factor,
        };
        if self.windows[index].screen_told == Some(screen) {
            return;
        }
        self.windows[index].screen_told = Some(screen);
        let id = self.windows[index].id;
        self.app.screen(id, screen);
    }

    /// 窗口 `index` 要的这一次「改成这么大」（[`tondo::Window::resize`]）还没做的话做掉：悬浮的窗口大小由程序定，
    /// 换好表面的大小、重新排一遍，下一次提交合成器就照新大小摆。最大化、全屏、平铺时合成器定大小，只记下做过了。
    /// 还没配置好的窗口等配置好了再做（第一次配置会按合成器的意思改大小）。
    pub(crate) fn sync_resize(&mut self, index: usize) {
        let top = &mut self.windows[index];
        let wanted = top.spec.resize.clone();
        if !top.configured || wanted.is_none() || top.resized_to == wanted {
            return;
        }
        top.resized_to = wanted.clone();
        let floating = top
            .state
            .is_none_or(|state| !(state.maximized || state.fullscreen || state.tiled));
        let Some(resize) = wanted.filter(|_| floating) else {
            return;
        };
        let size = top.own_size(resize.size());
        if size == top.scaling.logical_size() {
            return;
        }
        top.scaling.set_logical_size(size);
        self.resized(index);
    }

    /// 应用要合成器对窗口 `index` 做的。拖窗口、弹窗口菜单要最近一次按下的序号。
    pub(crate) fn window_action(&self, index: usize, action: WindowAction) {
        let top = &self.windows[index];
        let window = &top.window;
        match action {
            WindowAction::Move => {
                if let Some((seat, serial)) = &self.last_press {
                    window.move_(seat, *serial);
                }
            }
            WindowAction::Maximize => window.set_maximized(),
            WindowAction::Unmaximize => window.unset_maximized(),
            WindowAction::Minimize => window.set_minimized(),
            WindowAction::ShowMenu { x, y } => {
                if let Some((seat, serial)) = &self.last_press {
                    // 窗口里的物理像素换成表面上的逻辑像素（内容外面还有一圈外框）。
                    let factor = top.scaling.factor();
                    let surface = |value: f64| ((value + f64::from(top.margin)) / factor).round();
                    window.show_window_menu(seat, *serial, (surface(x) as i32, surface(y) as i32));
                }
            }
        }
    }

    /// 按住外框的一条边：交给合成器拖着改大小。
    pub(crate) fn begin_resize(&self, index: usize, edge: Edge) {
        let edge = match edge {
            Edge::Top => ResizeEdge::Top,
            Edge::Bottom => ResizeEdge::Bottom,
            Edge::Left => ResizeEdge::Left,
            Edge::Right => ResizeEdge::Right,
            Edge::TopLeft => ResizeEdge::TopLeft,
            Edge::TopRight => ResizeEdge::TopRight,
            Edge::BottomLeft => ResizeEdge::BottomLeft,
            Edge::BottomRight => ResizeEdge::BottomRight,
        };
        if let Some((seat, serial)) = &self.last_press {
            self.windows[index].window.resize(seat, *serial, edge);
        }
    }

    /// 画一帧：先窗口、再每块弹出面，都交上去以后一起提交。一帧只挂一个帧回调：每个面各挂一个的话，
    /// 同一次刷新里回来好几个，每个都会再画一遍（一次刷新画好几帧，白费）。
    pub(crate) fn draw(&mut self, index: usize) {
        self.sync_rendering(index);
        self.refresh_frame(index);
        let top = &mut self.windows[index];
        let decorated = decorated(&top.decoration, top.frame_colors);
        match top.output.begin(decorated.as_ref(), &self.shared_images) {
            Ok(true) => {}
            // 没画，应用要画的都还在。
            Ok(false) => {
                top.woken = true;
                return self.arm_retry(index);
            }
            Err(broken) => {
                self.gpu_broke(index, broken);
                return self.arm_retry(index);
            }
        }
        top.woken = false;
        top.resized = false;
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
        self.sync_popups(index);
        // 这一帧画的时候换了配色（换主题时的渐变）：外框是照画之前的画的，再来一帧跟上。
        if self.windows[index].frame_style != self.app.frame_style() {
            self.windows[index].woken = true;
        }
        let window = self.present_window(index, &damage);
        let popups = self.present_popups(index);
        let top = &mut self.windows[index];
        let window_presented = window.is_some();
        match window.as_ref().or(popups.first()) {
            Some(presented) => {
                let surface = presented.surface();
                surface.frame(&self.queue, surface.clone());
                top.frame_on = Some(surface.clone());
            }
            // 动画还在走，这一刻没有看得见的变化：不带新画面，只要一个帧回调，跟着屏幕下次刷新再看。
            // 定时去看的话，刷新率高的屏幕上慢一拍，低的白醒一次，窗口看不见时还一直醒着。
            None if top.all_handed_over() && self.app.wants_frame(top.id) => {
                let surface = top.surface().clone();
                surface.frame(&self.queue, surface.clone());
                surface.commit();
                top.frame_on = Some(surface);
            }
            // 有改动却什么都没交出去（缓冲区都被压着、弹出面还没配置好、显卡刚退回 CPU）：隔一会儿再试。
            None if top.woken || self.app.wants_frame(top.id) => self.arm_retry(index),
            None => {}
        }
        for presented in window.into_iter().chain(popups) {
            presented.finish();
        }
        if window_presented {
            self.windows[index].previous_frame = started.elapsed();
            self.arm_tidying(index);
        }
    }

    /// 应用要的画法和窗口现在用的不一样（开始、结束用显卡，显卡用不了了）：窗口和它的弹出面都换上新的画布，
    /// 应用看到新画布会整面画。
    fn sync_rendering(&mut self, index: usize) {
        let top = &mut self.windows[index];
        let wanted = self.gpu.wanted(&*self.app, top.id, &mut top.motion);
        if top.output.uses(wanted.as_ref()) {
            return;
        }
        let surface = self.windows[index].surface().clone();
        let output = self.output_for(wanted, &surface);
        let top = &mut self.windows[index];
        let bounds = top.output.bounds();
        top.output = output;
        top.output.resize(bounds.width as u32, bounds.height as u32);
        self.switch_popups(index);
        self.gpu.release_unused();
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
            // 不等帧回调：窗口看不见时它一直不来，显卡就一直占着。
            client.draw(index);
            client.gpu.release_unused();
            None
        }));
    }

    /// 在 `surface` 上用 `wanted`（`None` 是 CPU）画的画布。显卡交不了画面时退回 CPU。
    pub(crate) fn output_for(
        &mut self,
        wanted: Option<std::sync::Arc<tondo_gpu::GpuContext>>,
        surface: &WlSurface,
    ) -> Output {
        if let Some(context) = wanted {
            if let Some(ring) = self.shared_images.ring(&context) {
                return Output::shared(ring);
            }
            match Output::gpu(context, &self.connection, surface, (1, 1)) {
                Ok(output) => return output,
                Err(error) => self.gpu.give_up(error),
            }
        }
        Output::shm(&self.shm, (1, 1))
    }

    /// 显卡交不了画面了：以后都用 CPU 画，马上按 CPU 重画一帧。
    pub(crate) fn gpu_broke(&mut self, index: usize, Broken(why): Broken) {
        self.gpu.give_up(why);
        self.windows[index].woken = true;
    }

    /// 按应用当前的外框样子建好窗口 `index` 的外框、定好颜色；外框换了就重新盖、整面交。
    fn refresh_frame(&mut self, index: usize) {
        let style = self.app.frame_style();
        let top = &mut self.windows[index];
        let bounds = top.output.bounds();
        let content = Size {
            width: bounds.width as u32,
            height: bounds.height as u32,
        };
        let rebuilt = top
            .decoration
            .rebuild(content, top.margin, top.scaling.factor(), &style);
        let colors = top.decoration.colors(&style);
        if rebuilt || top.frame_colors != Some(colors) {
            top.frame_colors = Some(colors);
            top.output.invalidate();
        }
        top.frame_style = style;
    }

    /// 窗口变了的区域交给合成器（还没提交）。没变、交不出去时返回 `None`。
    fn present_window(&mut self, index: usize, damage: &Damage) -> Option<Presented> {
        let top = &mut self.windows[index];
        if damage.is_empty() && !top.output.has_unsent() {
            return None;
        }
        let surface = top.window.wl_surface().clone();
        let wanted = top.backdrop();
        let margin = top.decoration.margin() as i32;
        let (width, height) = top.scaling.logical_size();
        let content = Rect::new(margin, margin, width as i32, height as i32);
        let geometry = SurfaceGeometry {
            surface: (content.right() + margin, content.bottom() + margin),
            content,
            radius: top.decoration.radius(&top.frame_style),
            // 再外面的阴影点了穿过去。
            input: content.inset(-(RESIZE_REACH as i32).min(margin)),
        };
        top.regions
            .apply(wanted, geometry, &surface, &self.compositor);
        // 有外框时表面上有透明的阴影和圆角，不管应用的窗口底是什么都要带透明通道的格式。
        let pixels = if top.decoration.frame().is_some() {
            Backdrop::Translucent
        } else {
            wanted
        };
        let decorated = decorated(&top.decoration, top.frame_colors);
        match top.output.present(damage, &surface, pixels, decorated) {
            Ok(presented) => presented,
            Err(broken) => {
                self.gpu_broke(index, broken);
                None
            }
        }
    }

    /// 旧大小的缓冲区拖着改大小时还要接着用，停下来才丢；停下来以后可能再没有一帧，所以定个时刻。
    fn arm_tidying(&mut self, index: usize) {
        let top = &mut self.windows[index];
        if top.tidying.is_some() || !top.output.has_old_sizes() {
            return;
        }
        let window = top.id;
        let inserted = self.loop_handle.insert_source(
            Timer::from_duration(TIDY_DELAY),
            move |_, _, client| {
                if let Some(index) = client.index_of(window) {
                    client.windows[index].tidying = None;
                    client.windows[index].output.drop_old_sizes();
                }
                TimeoutAction::Drop
            },
        );
        self.windows[index].tidying = inserted.ok();
    }

    fn arm_retry(&mut self, index: usize) {
        let top = &mut self.windows[index];
        if top.retry.is_some() {
            return;
        }
        let window = top.id;
        let inserted = self.loop_handle.insert_source(
            Timer::from_duration(RETRY_DELAY),
            move |_, _, client| {
                if let Some(index) = client.index_of(window) {
                    client.windows[index].retry = None;
                }
                // 画不画由这次醒来最后的 after_event 看：等着的这段时间里交了画面、挂了帧回调的，等它回来
                // 再画，不在两次刷新之间多画一帧。
                TimeoutAction::Drop
            },
        );
        self.windows[index].retry = inserted.ok();
    }
}

/// 窗口这一帧的外框；贴满、不画外框时没有。
fn decorated(decoration: &Decoration, colors: Option<(Color, Color)>) -> Option<Decorated<'_>> {
    let (border, shadow) = colors?;
    Some(Decorated {
        frame: decoration.frame()?,
        border,
        shadow,
    })
}
