//! 把一个 [`App`] 接到平台上：平台的输入变成控件的事件，状态变了重新生成描述、对上新旧、
//! 排版，再按自动算出的变化区域画。
//!
//! 应用开着几个窗口就有几个 [`Pane`]（各自的控件树、焦点、悬停、弹出面、定时）；应用状态、字体、
//! 主题是共用的（[`Common`]）。状态一改所有窗口一起重新描述：别的窗口可能也看这份状态，没变的窗口
//! 对上新旧以后没有变化区域，不画。

use std::rc::Rc;
use std::time::{Duration, Instant};

use tondo::{
    accesskit, Application, Backdrop, Canvas, CaretBlink, Damage, FrameContext, FrameStyle,
    InputEvent, Modifiers, PaintTarget, PointerShape, Rect, Size, Spring, SpringParams,
    SystemSettings, TextSystem, Tray, TrayEvent, Window, WindowId, WindowRequests, WindowState,
};

use crate::theme::Grounds;
use crate::tree::{NodeId, Surface, Tree};
use crate::widget::Shared;
use crate::{App, Handle, Theme};

/// 刚从空闲醒来的第一帧按这么长推进动画：按真实间隔会是好几秒，按 0 则这一帧白画。
const FIRST_FRAME_SECONDS: f64 = 1.0 / 120.0;

/// 往下弹的菜单离锚点空多少（逻辑像素）；子菜单往上挪这么多，和菜单的内边距一样。
const MENU_GAP: f32 = 6.0;

pub struct Runtime<A: App> {
    common: Common<A>,
    /// 应用报的窗口。只在平台同步（[`Application::windows`]）时增删：平台手里的编号这里都认得。
    panes: Vec<Pane<A>>,
    /// 换主题时从哪套过渡到哪套，走到几成，上次推到哪一刻（几个窗口各自画帧时都推，按时刻推才不会
    /// 推快了）。
    theme_from: Theme,
    theme_target: Theme,
    theme_mix: Spring,
    theme_tick: Option<Instant>,
    /// 别的线程交回来的改动（[`App::started`] 给出去的那个句柄）。
    handle: Handle<A>,
    /// 测试按帧推时间，输入也要按同一个钟，定时才对得上。
    #[cfg(test)]
    test_clock: Option<Instant>,
}

/// 各窗口共用的。动某个窗口之前 `shared` 里的缩放、窗口底色换成那个窗口的（[`Runtime::enter`]）。
struct Common<A: App> {
    app: A,
    shared: Shared,
    /// 应用状态改过、还没重新生成描述（所有窗口一起）。
    view_stale: bool,
    /// 现在按着的 Ctrl、Shift 这些（[`crate::EventCx::modifiers`]）：座位上只有一套，哪个窗口都一样。
    modifiers: Modifiers,
    /// 系统的双击间隔（[`crate::EventCx::double_click`]）。
    double_click: Duration,
    /// 系统里光标怎么闪（[`crate::EventCx::caret_blink`]）。
    caret_blink: CaretBlink,
    /// 应用要的整体放大（[`App::zoom`]）：排版、画都按屏幕缩放乘上它；和平台来往（窗口大小、弹出面的缩放）
    /// 时在这里乘、除，里面一律是物理像素。
    zoom: f32,
    /// 系统设置里开着「少动画」。
    system_reduced_motion: bool,
}

/// 拖进窗口里来的东西：有哪几种、谁拖的、停在哪（窗口坐标，物理像素），现在接着它的控件。
#[derive(Clone, Copy)]
struct IncomingDrag {
    offered: tondo::TransferKinds,
    origin: tondo::DragOrigin,
    at: (f64, f64),
    taker: Option<NodeId>,
}

/// 一个窗口：控件树和只属于它的悬停、按住、焦点、弹出面、定时、画帧统计。
struct Pane<A: App> {
    id: WindowId,
    /// 应用还报着它。不报了、平台还没收的那一会儿不描述、不交输入（回调里它的状态可能已经没了）。
    listed: bool,
    /// 标题：读屏软件念窗口的名字。
    title: String,
    backdrop: Backdrop,
    /// 垫在最底下的几种底（透明窗口的带透明度）。
    grounds: Grounds,
    tree: Tree<A>,
    size: Size,
    scale: f32,
    full_repaint: bool,
    /// 指针在哪个面上、在哪：内容在指针底下滚过去时，悬停要跟着换。
    pointer_surface: Surface,
    pointer: Option<(f64, f64)>,
    /// 画过的弹出面：没画过的要整面画（画布是新的也要，见 [`tondo::PaintTarget::fresh`]）。
    painted_popups: Vec<NodeId>,
    /// 指针下面从根到最深的那一串节点。
    hovered: Vec<NodeId>,
    captured: Option<NodeId>,
    /// 按住的那个拖着东西过别的控件（[`crate::EventCx::carry`]）：现在接着它的是谁。
    carry: Option<carry::Carry>,
    focused: Option<NodeId>,
    /// 焦点的样子显着（[`crate::widget::Event::ShowFocus`]）：用键盘挪的焦点，之后指针还没按下、没挪到别的控件上。
    focus_shown: bool,
    /// 最近是谁在操作：按键以后控件要的焦点显出来（方向键在侧栏里换项、快捷键叫输入框拿焦点），指针以后不显。
    driver: focus::Driver,
    /// 焦点显出来、挪了，等排完版滚到看得见。
    reveal_pending: bool,
    /// 要露出光标的控件，等排完版滚到看得见。
    caret_to_reveal: Option<NodeId>,
    /// 对话框开着时把焦点挪进去之前它在哪：关了还回去。
    focus_before_dialog: Option<Option<NodeId>>,
    /// 这一阵画帧的统计（[`App::frame_stats`]）。
    frames: Frames,
    /// 窗口管理器给的状态（[`App::window_state`]）。
    window_state: WindowState,
    /// 要过剪贴板的控件：读到了交给它。
    paste_target: Option<NodeId>,
    /// 应用自己要读剪贴板（[`App::clipboard_read`]）还没读到：读到了交给应用，不交给控件。
    app_reads: bool,
    /// 这一下按下有控件说不动焦点（[`crate::EventCx::keep_focus`]）。
    press_keeps_focus: bool,
    /// 拖进窗口里来的东西（[`IncomingDrag`]）。
    dragging_in: Option<IncomingDrag>,
    /// 控件定的时间，每个控件一个（[`crate::EventCx::wake_after`]）。
    timers: Vec<(NodeId, Instant)>,
    /// 控件对窗口的请求，交给平台前先攒着。
    requests: WindowRequests,
    /// 上一帧推动画推到了哪一刻；不在动时是 `None`。
    last_tick: Option<Instant>,
    /// 上次给读屏软件树以后，读屏软件看得见的可能变了（重新描述、排版、换焦点）。
    access_stale: bool,
    /// 窗口里唯一的那一块悬停底，它的家（侧栏选中的那一项），上一帧画成的样子。
    glow: crate::glow::Glow<NodeId>,
    glow_home: Option<NodeId>,
    painted_glow: Option<crate::glow::Look>,
    /// 上一帧真正重画了的区域，测试拿它确认滚动时挪了像素、没整块重画。
    #[cfg(test)]
    repainted: Damage,
}

impl<A: App> Runtime<A> {
    pub fn new(mut app: A) -> Self {
        let theme = app.theme();
        let zoom = app.zoom();
        let labels = Rc::new(app.labels());
        let handle = Handle::new();
        app.started(handle.clone());
        let mut runtime = Self {
            common: Common {
                app,
                shared: Shared {
                    text: TextSystem::new(),
                    theme,
                    scale: 1.0,
                    text_scale: 1.0,
                    labels,
                    grounds: theme.palette.grounds(Backdrop::Opaque),
                    composited: true,
                    ground: theme.palette.window,
                    pictures: Default::default(),
                    underglow: crate::widget::Underglow::Absent,
                    window_glow: None,
                    kept_glass: None,
                    incoming_drag: None,
                },
                view_stale: true,
                modifiers: Modifiers::default(),
                double_click: SystemSettings::default().double_click,
                caret_blink: CaretBlink::default(),
                zoom,
                system_reduced_motion: false,
            },
            panes: Vec::new(),
            theme_from: theme,
            theme_target: theme,
            theme_mix: Spring::new(1.0, SpringParams::FADE),
            theme_tick: None,
            handle,
            #[cfg(test)]
            test_clock: None,
        };
        runtime.sync_panes();
        runtime
    }

    pub fn app(&self) -> &A {
        &self.common.app
    }

    /// 窗口 `window` 里某一种控件按树的顺序都在哪（测试按种类找控件用）：
    /// `bounds_of::<Segmented<App>>(MAIN_WINDOW)`。
    pub fn bounds_of<W: 'static>(&self, window: WindowId) -> Vec<Rect> {
        let tree = &self.pane(window).tree;
        let found = tree.collect(|widget| widget.as_any().is::<W>());
        found.into_iter().map(|id| tree.bounds(id)).collect()
    }

    /// 窗口 `window` 里自己全看得见、画到自己外面的那一圈（焦点圈、悬停圈、按下时冒出去的边）却被裁掉一截的
    /// 控件（测试核对用）：各自的范围和它裁剩的范围。滚动区里排得贴着边就会这样，见 [`crate::Scroll::flush`]。
    pub fn cut_outlines(&self, window: WindowId) -> Vec<(Rect, Rect)> {
        self.pane(window)
            .tree
            .cut_outlines(self.common.shared.scale, &self.common.shared.theme)
    }

    /// 窗口 `window` 里某种控件各自整块画多浓（测试看淡入淡出），顺序和 [`Self::bounds_of`] 一样。
    #[cfg(test)]
    pub(crate) fn opacities_of<W: 'static>(&self, window: WindowId) -> Vec<f32> {
        let tree = &self.pane(window).tree;
        let found = tree.collect(|widget| widget.as_any().is::<W>());
        found.into_iter().map(|id| tree.opacity(id)).collect()
    }

    /// 窗口 `window` 里某一点下面最深的那个控件的范围（测试按位置找控件用）。
    pub fn bounds_at(&self, window: WindowId, x: f64, y: f64) -> Option<Rect> {
        let tree = &self.pane(window).tree;
        tree.hit(Surface::Window, x, y)
            .last()
            .map(|id| tree.bounds(*id))
    }

    /// 窗口 `window` 的弹出面 `id` 整面从头画到 `canvas` 上，不动记录（测试核对用，同
    /// [`Self::paint_all`]）。
    pub fn paint_all_popup(&mut self, window: WindowId, id: u64, canvas: &mut Canvas) {
        let bounds = canvas.bounds();
        let (common, pane) = self.enter(window);
        pane.tree.paint_popup(
            NodeId::from_bits(id),
            &mut canvas.painter(bounds),
            &mut common.shared,
        );
    }

    /// 窗口 `window` 整窗从头画到 `canvas` 上，不动「上次画到哪」的记录：测试拿它核对增量画出来的画面。
    pub fn paint_all(&mut self, window: WindowId, canvas: &mut Canvas) {
        let bounds = canvas.bounds();
        let (common, pane) = self.enter(window);
        pane.tree
            .paint_everything(&mut canvas.painter(bounds), &mut common.shared);
    }

    fn pane(&self, window: WindowId) -> &Pane<A> {
        self.panes
            .iter()
            .find(|pane| pane.id == window)
            .expect("平台只拿报过、还没收的窗口来调")
    }

    /// 要动窗口 `window`：共用的缩放、窗口底色、拖进来的东西换成它的。
    fn enter(&mut self, window: WindowId) -> (&mut Common<A>, &mut Pane<A>) {
        let pane = self
            .panes
            .iter_mut()
            .find(|pane| pane.id == window)
            .expect("平台只拿报过、还没收的窗口来调");
        self.common.shared.scale = pane.scale * self.common.zoom;
        self.common.shared.grounds = pane.grounds;
        self.common.shared.composited = pane.window_state.composited;
        self.common.shared.incoming_drag = pane.dragging_in.map(|drag| drag.origin);
        (&mut self.common, pane)
    }

    /// 照应用现在报的窗口增删 [`Pane`]，返回报的。新的要描述一遍。
    fn sync_panes(&mut self) -> Vec<Window> {
        let listed = self.common.app.windows();
        self.panes
            .retain(|pane| listed.iter().any(|window| window.id == pane.id));
        let theme = self.common.shared.theme;
        for window in &listed {
            if !self.panes.iter().any(|pane| pane.id == window.id) {
                self.panes.push(Pane::new(window, &theme));
                self.common.view_stale = true;
            }
        }
        listed
    }

    /// 重新生成每个窗口的描述、对上新旧；换了主题从现在的样子渐变过去。应用不再报的窗口不描述了，
    /// 等平台同步时收掉。
    fn rebuild(&mut self, now: Instant) {
        self.common.view_stale = false;
        self.apply_motion();
        let labels = self.common.app.labels();
        if *self.common.shared.labels != labels {
            self.common.shared.labels = Rc::new(labels);
        }
        let zoom = self.common.app.zoom();
        if zoom != self.common.zoom {
            self.common.zoom = zoom;
            for pane in &mut self.panes {
                pane.tree.invalidate_layout();
                pane.full_repaint = true;
                // 窗口没变大，按应用的单位量的大小变了：按它排版的（分栏宽、预览内容多大）要重新知道。
                if pane.scale > 0.0 {
                    let unit = pane.scale * zoom;
                    let logical = |physical: u32| (physical as f32 / unit).round() as u32;
                    let size = (logical(pane.size.width), logical(pane.size.height));
                    self.common.app.resized(pane.id, size);
                }
            }
        }
        let theme = self.common.app.theme();
        if theme != self.theme_target {
            self.theme_from = self.common.shared.theme;
            self.theme_target = theme;
            self.theme_mix.jump_to(0.0);
            self.theme_mix.set_target(1.0);
            self.theme_tick = None;
        }
        let listed = self.common.app.windows();
        for pane in &mut self.panes {
            let spec = listed.iter().find(|window| window.id == pane.id);
            pane.listed = spec.is_some();
            if let Some(spec) = spec {
                pane.backdrop = spec.backdrop;
                pane.title.clone_from(&spec.title);
            }
        }
        self.refresh_colors();
        for index in 0..self.panes.len() {
            let window = self.panes[index].id;
            let (common, pane) = self.enter(window);
            pane.rebuild(common, now);
        }
    }

    /// 系统要少动画、应用关了动画：这个线程上的弹簧直接到位。
    fn apply_motion(&self) {
        let common = &self.common;
        tondo::set_reduced_motion(common.system_reduced_motion || !common.app.animations());
    }

    /// 主题（过渡中按走到的那一步）和各窗口的底色定下来；变了的窗口整窗重画，字号、控件高换了的重排。
    fn refresh_colors(&mut self) {
        let theme = self
            .theme_from
            .mix(&self.theme_target, self.theme_mix.value() as f32);
        let old = self.common.shared.theme;
        let changed = theme != old;
        let resized = (theme.text, theme.control_height) != (old.text, old.control_height);
        self.common.shared.theme = theme;
        for pane in &mut self.panes {
            pane.refresh_grounds(&theme);
            pane.full_repaint |= changed;
            if resized {
                pane.tree.invalidate_layout();
            }
        }
    }

    /// 主题渐变推到 `now`。
    fn step_theme(&mut self, now: Instant) {
        if self.theme_mix.is_settled() {
            return;
        }
        let seconds = self.theme_tick.map_or(FIRST_FRAME_SECONDS, |last| {
            now.saturating_duration_since(last).as_secs_f64()
        });
        self.theme_mix.step(seconds);
        self.theme_tick = Some(now);
        self.refresh_colors();
    }

    /// 画窗口 `window` 的一帧：到点的定时、推动画、重新描述、排版，再按变化区域画。
    fn paint_frame(
        &mut self,
        window: WindowId,
        frame: FrameContext,
        canvas: &mut dyn PaintTarget,
        damage: &mut Damage,
    ) {
        let (common, pane) = self.enter(window);
        pane.fire_timers(common, frame.now);
        pane.animate(frame.now);
        self.step_theme(frame.now);
        if self.common.app.ticking() {
            self.common.app.tick(frame.now);
            self.common.view_stale = true;
        }
        if self.common.view_stale {
            self.rebuild(frame.now);
        }
        let (common, pane) = self.enter(window);
        pane.paint(common, frame.now, canvas, damage);
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        return self.test_clock.unwrap_or_else(Instant::now);
        #[cfg(not(test))]
        Instant::now()
    }
}

impl<A: App> Application for Runtime<A> {
    /// 应用报的窗口；大小是放大前的逻辑像素，交给平台时乘上放大。
    fn windows(&mut self) -> Vec<Window> {
        let zoom = self.common.zoom;
        let zoomed = |(width, height): (u32, u32)| {
            (
                (width as f32 * zoom).round() as u32,
                (height as f32 * zoom).round() as u32,
            )
        };
        self.sync_panes()
            .into_iter()
            .map(|mut window| {
                window.size = zoomed(window.size);
                window.min_size = zoomed(window.min_size);
                window
            })
            .collect()
    }

    fn set_waker(&mut self, waker: tondo::Waker) {
        self.handle.set_waker(waker);
    }

    /// 少动画：这个线程上的弹簧从此直接到位；字体缩放变了所有窗口重排、整面重画；应用照它换配色。
    fn system_settings(&mut self, settings: SystemSettings) {
        self.common.system_reduced_motion = settings.reduced_motion;
        self.apply_motion();
        let common = &mut self.common;
        common.double_click = settings.double_click;
        common.caret_blink = settings.caret_blink;
        if settings.text_scale != common.shared.text_scale {
            common.shared.text_scale = settings.text_scale;
            for pane in &mut self.panes {
                pane.tree.invalidate_layout();
                pane.full_repaint = true;
            }
        }
        common.app.system_settings(settings);
        common.view_stale = true;
    }

    fn tray(&self) -> Option<Tray> {
        self.common.app.tray()
    }

    fn background_work(&self) -> bool {
        self.common.app.background_work()
    }

    fn tray_event(&mut self, event: TrayEvent) {
        self.common.app.tray_event(event);
        self.common.view_stale = true;
    }

    fn launches(&self) -> Vec<u64> {
        self.common.app.launches()
    }

    fn clipboard_writes(&mut self) -> Vec<tondo::ClipboardWrite> {
        self.common.app.clipboard_writes()
    }

    fn launch_token(&mut self, id: u64, token: Option<String>) {
        self.common.app.launch_token(id, token);
        self.common.view_stale = true;
    }

    fn woken(&mut self) {
        let changes = self.handle.take();
        self.common.view_stale |= !changes.is_empty();
        for change in changes {
            change(&mut self.common.app);
        }
    }

    fn screen(&mut self, window: WindowId, screen: tondo::Screen) {
        self.common.app.screen(window, screen);
        self.common.view_stale = true;
    }

    fn configure(&mut self, window: WindowId, size: Size, scale: f64) {
        let (common, pane) = self.enter(window);
        let changed = (size, scale as f32) != (pane.size, pane.scale);
        pane.configure(size, scale as f32);
        if changed && scale > 0.0 {
            let unit = scale as f32 * common.zoom;
            let logical = |physical: u32| (physical as f32 / unit).round() as u32;
            common
                .app
                .resized(window, (logical(size.width), logical(size.height)));
            common.view_stale = true;
        }
    }

    fn input(&mut self, window: WindowId, event: InputEvent, requests: &mut WindowRequests) {
        let now = self.now();
        let (common, pane) = self.enter(window);
        pane.frames.interrupted();
        pane.fire_timers(common, now);
        if self.common.view_stale {
            self.rebuild(now);
        }
        let (common, pane) = self.enter(window);
        pane.catch_up(common, now);
        pane.input(common, event, now);
        pane.serve_app(common, now);
        *requests = std::mem::take(&mut pane.requests);
    }

    fn window_requests(&mut self, window: WindowId, requests: &mut WindowRequests) {
        let now = self.now();
        // 应用要焦点的控件可能这一次才描述出来。
        if self.common.view_stale {
            self.rebuild(now);
        }
        let (common, pane) = self.enter(window);
        pane.serve_app(common, now);
        *requests = std::mem::take(&mut pane.requests);
    }

    fn wants_frame(&self, window: WindowId) -> bool {
        self.common.view_stale
            || !self.theme_mix.is_settled()
            || self.common.app.ticking()
            || self.pane(window).wants_frame()
    }

    fn paint(
        &mut self,
        window: WindowId,
        frame: FrameContext,
        canvas: &mut dyn PaintTarget,
        damage: &mut Damage,
    ) {
        let started = Instant::now();
        self.paint_frame(window, frame, canvas, damage);
        self.tally_frame(window, frame.now, started.elapsed(), damage);
    }

    fn text_cursor(&self, window: WindowId) -> Option<Rect> {
        self.pane(window).text_cursor()
    }

    fn pointer_shape(&self, window: WindowId) -> PointerShape {
        self.pane(window).pointer_shape(&self.common.shared.theme)
    }

    fn next_wakeup(&self, window: WindowId) -> Option<Instant> {
        self.pane(window).next_wakeup()
    }

    fn popups(&self, window: WindowId) -> Vec<tondo::Popup> {
        self.pane(window).popup_list(self.common.zoom)
    }

    fn paint_popup(
        &mut self,
        window: WindowId,
        id: u64,
        canvas: &mut dyn PaintTarget,
        damage: &mut Damage,
    ) {
        let (common, pane) = self.enter(window);
        pane.paint_popup_surface(common, id, canvas, damage);
    }

    fn accessibility_tree(&mut self, window: WindowId) -> accesskit::TreeUpdate {
        let (_, pane) = self.enter(window);
        pane.access_stale = false;
        // 菜单开着时按键归最里层的菜单（见 [`Pane::input`]），读屏软件的焦点也在那。
        let focus = pane.tree.open_menu().or(pane.focused);
        pane.tree.accessibility(&pane.title, focus)
    }

    fn accessibility_update(&mut self, window: WindowId) -> Option<accesskit::TreeUpdate> {
        let (_, pane) = self.enter(window);
        let stale = pane.tree.take_access_changed() | pane.access_stale;
        stale.then(|| self.accessibility_tree(window))
    }

    fn accessibility_action(&mut self, window: WindowId, request: accesskit::ActionRequest) {
        let now = self.now();
        if self.common.view_stale {
            self.rebuild(now);
        }
        let (common, pane) = self.enter(window);
        pane.catch_up(common, now);
        pane.accessibility_action(common, &request, now);
    }

    fn rendering(&self, window: WindowId) -> tondo::Rendering {
        self.common.app.rendering(window)
    }

    /// 窗口的边和阴影跟着主题走，换主题时和画面一起渐变。
    fn frame_style(&self) -> FrameStyle {
        let theme = &self.common.shared.theme;
        FrameStyle {
            radius: theme.radius.window * self.common.zoom,
            border: theme.palette.frame_border,
            shadow: theme.palette.frame_shadow,
        }
    }
}

#[path = "runtime_carry.rs"]
mod carry;
#[path = "runtime_focus.rs"]
mod focus;
#[path = "runtime_frames.rs"]
mod frames;
#[path = "runtime_glow.rs"]
mod glow;
#[path = "runtime_input.rs"]
mod input;
#[path = "runtime_pane.rs"]
mod pane;
#[path = "runtime_popups.rs"]
mod popups;

pub use frames::FrameStats;
use frames::Frames;

#[cfg(test)]
#[path = "harness.rs"]
mod harness;

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "scroll_tests.rs"]
mod scroll_tests;

#[cfg(test)]
#[path = "header_tests.rs"]
mod header_tests;

#[cfg(test)]
#[path = "keyboard_tests.rs"]
mod keyboard_tests;

#[cfg(test)]
#[path = "looks_tests.rs"]
mod looks_tests;

#[cfg(test)]
#[path = "controls_tests.rs"]
mod controls_tests;

#[cfg(test)]
#[path = "overlay_tests.rs"]
mod overlay_tests;

#[cfg(test)]
#[path = "media_tests.rs"]
mod media_tests;

#[cfg(test)]
#[path = "video_tests.rs"]
mod video_tests;

#[cfg(test)]
#[path = "hover_overlay_tests.rs"]
mod hover_overlay_tests;
#[cfg(test)]
#[path = "slider_hint_tests.rs"]
mod slider_hint_tests;

#[cfg(test)]
#[path = "text_tests.rs"]
mod text_tests;

#[cfg(test)]
#[path = "faded_tests.rs"]
mod faded_tests;

#[cfg(test)]
#[path = "markdown_editor_tests.rs"]
mod markdown_editor_tests;

#[cfg(test)]
#[path = "long_markdown_tests.rs"]
mod long_markdown_tests;

#[cfg(test)]
#[path = "markdown_costs_tests.rs"]
mod markdown_costs_tests;

#[cfg(test)]
#[path = "markdown_view_tests.rs"]
mod markdown_view_tests;

#[cfg(test)]
#[path = "text_motion_tests.rs"]
mod text_motion_tests;

#[cfg(test)]
#[path = "reveal_tests.rs"]
mod reveal_tests;

#[cfg(test)]
#[path = "delayed_tests.rs"]
mod delayed_tests;

#[cfg(test)]
#[path = "between_tests.rs"]
mod between_tests;

#[cfg(test)]
#[path = "checkerboard_tests.rs"]
mod checkerboard_tests;

#[cfg(test)]
#[path = "fitted_tests.rs"]
mod fitted_tests;

#[cfg(test)]
#[path = "floating_tests.rs"]
mod floating_tests;

#[cfg(test)]
#[path = "zoom_image_tests.rs"]
mod zoom_image_tests;

#[cfg(test)]
#[path = "carry_tests.rs"]
mod carry_tests;
#[cfg(test)]
#[path = "gestures_tests.rs"]
mod gestures_tests;

#[cfg(test)]
#[path = "shortcuts_tests.rs"]
mod shortcuts_tests;

#[cfg(test)]
#[path = "scroll_bar_tests.rs"]
mod scroll_bar_tests;

#[cfg(test)]
#[path = "split_button_tests.rs"]
mod split_button_tests;

#[cfg(test)]
#[path = "menu_tests.rs"]
mod menu_tests;

#[cfg(test)]
#[path = "options_tests.rs"]
mod options_tests;

#[cfg(test)]
#[path = "select_tests.rs"]
mod select_tests;

#[cfg(test)]
#[path = "details_tests.rs"]
mod details_tests;

#[cfg(test)]
#[path = "outline_tests.rs"]
mod outline_tests;

#[cfg(test)]
#[path = "overflow_row_tests.rs"]
mod overflow_row_tests;

#[cfg(test)]
#[path = "unfolded_tests.rs"]
mod unfolded_tests;

#[cfg(test)]
#[path = "split_fold_tests.rs"]
mod split_fold_tests;

#[cfg(test)]
#[path = "split_tests.rs"]
mod split_tests;

#[cfg(test)]
#[path = "dock_tests.rs"]
mod dock_tests;

#[cfg(test)]
#[path = "stack_tests.rs"]
mod stack_tests;

#[cfg(test)]
#[path = "dialog_tests.rs"]
mod dialog_tests;

#[cfg(test)]
#[path = "ring_tests.rs"]
mod ring_tests;

#[cfg(test)]
#[path = "busy_tests.rs"]
mod busy_tests;

#[cfg(test)]
#[path = "group_tests.rs"]
mod group_tests;

#[cfg(test)]
#[path = "glow_tests.rs"]
mod glow_tests;

#[cfg(test)]
#[path = "underglow_tests.rs"]
mod underglow_tests;

#[cfg(test)]
#[path = "handle_tests.rs"]
mod handle_tests;

#[cfg(test)]
#[path = "windows_tests.rs"]
mod windows_tests;

#[cfg(test)]
#[path = "access_tests.rs"]
mod access_tests;

#[cfg(test)]
#[path = "item_tests.rs"]
mod item_tests;

#[cfg(test)]
#[path = "motion_tests.rs"]
mod motion_tests;

#[cfg(test)]
#[path = "morph_tests.rs"]
mod morph_tests;

#[cfg(test)]
#[path = "title_bar_tests.rs"]
mod title_bar_tests;

#[cfg(test)]
#[path = "pointer_tests.rs"]
mod pointer_tests;

#[cfg(test)]
#[path = "records_costs_tests.rs"]
mod records_costs_tests;

#[cfg(test)]
#[path = "records_tests.rs"]
mod records_tests;

#[cfg(test)]
#[path = "settings_tests.rs"]
mod settings_tests;

#[cfg(test)]
#[path = "edit_menu_tests.rs"]
mod edit_menu_tests;

#[cfg(test)]
#[path = "reorder_tests.rs"]
mod reorder_tests;

#[cfg(test)]
#[path = "reorder_row_tests.rs"]
mod reorder_row_tests;

#[cfg(test)]
#[path = "nav_extras_tests.rs"]
mod nav_extras_tests;

#[cfg(test)]
#[path = "ctrl_wheel_tests.rs"]
mod ctrl_wheel_tests;

#[cfg(test)]
#[path = "past_end_tests.rs"]
mod past_end_tests;

#[cfg(test)]
#[path = "scroll_across_tests.rs"]
mod scroll_across_tests;

#[cfg(test)]
#[path = "dots_tests.rs"]
mod dots_tests;

#[cfg(test)]
#[path = "list_rail_tests.rs"]
mod list_rail_tests;

#[cfg(test)]
#[path = "move_tests.rs"]
mod move_tests;

#[cfg(test)]
#[path = "strip_tests.rs"]
mod strip_tests;

#[cfg(test)]
#[path = "stretch_tests.rs"]
mod stretch_tests;

#[cfg(test)]
#[path = "gathering_tests.rs"]
mod gathering_tests;

#[cfg(test)]
#[path = "pile_tests.rs"]
mod pile_tests;

#[cfg(test)]
#[path = "sliding_out_tests.rs"]
mod sliding_out_tests;

#[cfg(test)]
#[path = "swap_tests.rs"]
mod swap_tests;

#[cfg(test)]
#[path = "view_change_tests.rs"]
mod view_change_tests;

#[cfg(test)]
#[path = "inert_tests.rs"]
mod inert_tests;

#[cfg(test)]
#[path = "in_place_tests.rs"]
mod in_place_tests;

#[cfg(test)]
#[path = "list_focus_tests.rs"]
mod list_focus_tests;

#[cfg(test)]
#[path = "drop_into_tests.rs"]
mod drop_into_tests;

#[cfg(test)]
#[path = "dropdown_tests.rs"]
mod dropdown_tests;

#[cfg(test)]
#[path = "reorder_bar_tests.rs"]
mod reorder_bar_tests;

#[cfg(test)]
#[path = "unfold_tests.rs"]
mod unfold_tests;

#[cfg(test)]
#[path = "pages_tests.rs"]
mod pages_tests;

#[cfg(test)]
#[path = "key_capture_tests.rs"]
mod key_capture_tests;

#[cfg(test)]
#[path = "tag_tests.rs"]
mod tag_tests;

#[cfg(test)]
#[path = "option_card_tests.rs"]
mod option_card_tests;

#[cfg(test)]
#[path = "translucent_tests.rs"]
mod translucent_tests;

#[cfg(test)]
#[path = "nav_arrange_tests.rs"]
mod nav_arrange_tests;
