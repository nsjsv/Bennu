//! 测试用的窗口：按帧推、发输入，每一帧都核对控件层的三条不变量：
//! 1. 一帧里变了的像素全都落在报给合成器的区域里；
//! 2. 按区域画出来的画面，和此刻整窗从头画的一模一样。
//!
//! 3. 给读屏软件的树，它那边的库收得下。
//! 4. 定范围时跳过的整块，重走一遍什么都不变。
//!
//! 弹出面还要排成一串（见 [`check_stacking`]）。几个窗口时像平台那样照 [`Application::windows`]
//! 建、收各窗口的画布，每帧每个窗口都画、都核对；输入交给 [`Harness::target`] 那个窗口。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tondo::{
    Application, Axis, Canvas, Color, Damage, FrameContext, InputEvent, Key, KeyInput, Modifiers,
    PointerButton, Rect, ScrollDelta, Size, WindowId, WindowRequests, MAIN_WINDOW,
};

use super::sheets::Sheet;
use super::Runtime;
use crate::tree::Tree;
use crate::App;

const SETTLE_FRAMES: usize = 240;

pub(super) struct Harness<A: App> {
    pub(super) runtime: Runtime<A>,
    /// 开着的窗口各自的画布。
    surfaces: Vec<WindowSurface>,
    /// 输入交给哪个窗口（指针、键盘在哪个窗口上）。
    pub(super) target: WindowId,
    pub(super) now: Instant,
    frames: usize,
}

struct WindowSurface {
    id: WindowId,
    canvas: Sheet,
    /// 每块弹出面自己的画布。
    popups: HashMap<u64, Sheet>,
    /// 指针在哪个面上：`None` 是窗口。
    pointer_surface: Option<u64>,
}

impl<A: App> Harness<A> {
    /// 一开始就开着的窗口都是 `width × height`，后来开的按应用说的大小。
    pub(super) fn new(app: A, width: u32, height: u32) -> Self {
        let mut harness = Self {
            runtime: Runtime::new(app),
            surfaces: Vec::new(),
            target: MAIN_WINDOW,
            now: Instant::now(),
            frames: 0,
        };
        for window in harness.runtime.windows() {
            harness.open(window.id, width, height);
        }
        harness
    }

    fn open(&mut self, id: WindowId, width: u32, height: u32) {
        self.runtime.configure(id, Size { width, height }, 1.0);
        self.surfaces.push(WindowSurface {
            id,
            canvas: Sheet::new(width, height),
            popups: HashMap::new(),
            pointer_surface: None,
        });
    }

    /// 从现在起每个窗口几张画布轮着画，像直接交给合成器的图那样。
    pub(super) fn taking_turns(mut self) -> Self {
        for surface in &mut self.surfaces {
            let (width, height) = (
                surface.canvas.shown().width(),
                surface.canvas.shown().height(),
            );
            surface.canvas = Sheet::taking_turns(3, width, height);
        }
        self
    }

    /// 像平台那样照应用报的窗口建、收画布。
    fn sync_windows(&mut self) {
        let windows = self.runtime.windows();
        self.surfaces
            .retain(|surface| windows.iter().any(|window| window.id == surface.id));
        for window in windows {
            if !self.surfaces.iter().any(|surface| surface.id == window.id) {
                self.open(window.id, window.size.0, window.size.1);
            }
        }
    }

    /// 开着的窗口，按开的先后。
    pub(super) fn windows(&self) -> Vec<WindowId> {
        self.surfaces.iter().map(|surface| surface.id).collect()
    }

    fn surface(&self) -> &WindowSurface {
        self.surfaces
            .iter()
            .find(|surface| surface.id == self.target)
            .expect("输入交给的窗口开着")
    }

    fn surface_mut(&mut self) -> &mut WindowSurface {
        let target = self.target;
        self.surfaces
            .iter_mut()
            .find(|surface| surface.id == target)
            .expect("输入交给的窗口开着")
    }

    /// 输入交给的那个窗口的控件树。
    pub(super) fn tree(&self) -> &Tree<A> {
        &self.runtime.pane(self.target).tree
    }

    /// 在框架外面改了应用状态（像后台线程交回来那样）：之后要重新描述。
    pub(super) fn change(&mut self, change: impl FnOnce(&mut A)) {
        change(&mut self.runtime.common.app);
        self.runtime.common.view_stale = true;
    }

    /// 像平台被别的线程叫醒那样，让应用把交回来的改动做完。
    pub(super) fn woken(&mut self) {
        self.runtime.woken();
        self.sync_windows();
    }

    pub(super) fn send(&mut self, event: InputEvent) {
        self.request(event);
    }

    /// 发一个输入，拿回应用要窗口做的事（复制、粘贴、拖放）。
    pub(super) fn request(&mut self, event: InputEvent) -> WindowRequests {
        self.runtime.test_clock = Some(self.now);
        let mut requests = WindowRequests::default();
        self.runtime.input(self.target, event, &mut requests);
        self.sync_windows();
        requests
    }

    /// 指针移到 `surface` 面（`None` 是窗口）上的 `(x, y)`。像合成器那样：换了面先报离开原来的，
    /// 再报进了哪个面。
    pub(super) fn point_at(&mut self, surface: Option<u64>, x: f64, y: f64) {
        if surface != self.surface().pointer_surface {
            self.surface_mut().pointer_surface = surface;
            self.send(InputEvent::PointerLeft);
            self.send(InputEvent::PointerSurface(surface));
        }
        self.send(InputEvent::PointerMoved { x, y });
    }

    pub(super) fn click(&mut self, x: f64, y: f64) {
        self.send(InputEvent::PointerMoved { x, y });
        self.send(InputEvent::PointerPressed {
            x,
            y,
            button: PointerButton::Primary,
        });
        self.send(InputEvent::PointerReleased {
            x,
            y,
            button: PointerButton::Primary,
        });
    }

    /// 按一下 Esc，等停稳。
    pub(super) fn escape(&mut self) {
        self.send(InputEvent::Key(KeyInput {
            key: Key::Escape,
            text: None,
            modifiers: Modifiers::default(),
        }));
        self.settle();
    }

    /// 有窗口要画就画，直到都不要了。
    pub(super) fn settle(&mut self) {
        for _ in 0..SETTLE_FRAMES {
            if !self.wants_frame() {
                return;
            }
            self.frame();
        }
        let runtime = &self.runtime;
        let pane = runtime.pane(self.target);
        panic!(
            "{SETTLE_FRAMES} 帧以后还在要帧：描述过期 {}，整窗重画 {}，要重排 {}，有变化 {}，在动 {}",
            runtime.common.view_stale,
            pane.full_repaint,
            pane.tree.needs_layout(),
            pane.tree.has_damage(),
            pane.tree.is_animating()
        );
    }

    /// 有哪个窗口还要画。
    pub(super) fn wants_frame(&self) -> bool {
        self.surfaces
            .iter()
            .any(|surface| self.runtime.wants_frame(surface.id))
    }

    /// 画一帧：每个窗口，再画它的每块弹出面（像平台那样：新的、换了大小的弹出面给一块新画布）。
    /// 窗口和每块弹出面都核对前两条不变量，窗口再核对第三条。返回输入交给的那个窗口报的变化区域。
    pub(super) fn frame(&mut self) -> Damage {
        let frame = FrameContext {
            now: self.now,
            previous_frame: Duration::ZERO,
        };
        self.now += Duration::from_micros(16_667);
        self.frames += 1;
        // 平台每次处理完事件都要问一遍，描述过期的在这里就重新描述好了：帧里推动画时已经是新的一份，还没排版。
        let windows: Vec<WindowId> = self.surfaces.iter().map(|surface| surface.id).collect();
        for window in windows {
            (self.runtime).window_requests(window, &mut WindowRequests::default());
        }
        let mut target_damage = Damage::default();
        let mut surfaces = std::mem::take(&mut self.surfaces);
        for surface in &mut surfaces {
            let damage = self.paint_window(surface, frame);
            if surface.id == self.target {
                target_damage = damage;
            }
        }
        self.surfaces = surfaces;
        self.sync_windows();
        target_damage
    }

    fn paint_window(&mut self, surface: &mut WindowSurface, frame: FrameContext) -> Damage {
        let window = surface.id;
        let (before, damage) = surface.canvas.frame(|canvas, damage| {
            self.runtime.paint(window, frame, canvas, damage);
        });
        let shown = surface.canvas.shown();
        let mut reference = Canvas::new(shown.width(), shown.height());
        self.runtime.paint_all(window, &mut reference);
        check(self.frames, "窗口", &before, shown, &damage, &reference);
        // 编号撞了、焦点指着没报的控件，读屏那边的库当场崩掉，整个程序跟着没。
        accesskit_consumer::Tree::new(self.runtime.pane(window).readable(), true);
        let popups = self.runtime.popups(window);
        check_stacking(self.frames, &popups);
        surface
            .popups
            .retain(|id, _| popups.iter().any(|popup| popup.id == *id));
        for popup in popups {
            if !surface.popups.contains_key(&popup.id) {
                self.place(window, &popup);
            }
            let size = popup.size;
            let canvas = surface
                .popups
                .entry(popup.id)
                .or_insert_with(|| surface.canvas.another(size.width, size.height));
            let shown = canvas.shown();
            if (shown.width(), shown.height()) != (size.width, size.height) {
                *canvas = canvas.another(size.width, size.height);
            }
            let (before, popup_damage) = canvas.frame(|canvas, damage| {
                self.runtime.paint_popup(window, popup.id, canvas, damage);
            });
            let mut reference = Canvas::new(size.width, size.height);
            self.runtime
                .paint_all_popup(window, popup.id, &mut reference);
            check(
                self.frames,
                "弹出面",
                &before,
                canvas.shown(),
                &popup_damage,
                &reference,
            );
        }
        self.runtime.check_settled(window);
        damage
    }

    /// 像四周都放得下的合成器那样摆新的弹出面：往下弹的贴着锚点底边，往旁边弹的贴着锚点右边。
    fn place(&mut self, window: WindowId, popup: &tondo::Popup) {
        let anchor = popup.anchor;
        let (x, y) = match popup.side {
            tondo::PopupSide::Below => (anchor.x, anchor.bottom()),
            tondo::PopupSide::Beside => (anchor.right(), anchor.y),
        };
        self.runtime.input(
            window,
            InputEvent::PopupPlaced {
                id: popup.id,
                x: x + popup.offset.0,
                y: y + popup.offset.1,
            },
            &mut WindowRequests::default(),
        );
    }

    /// 弹出面上的一个像素。
    /// 像平台换了画法那样：窗口和每块弹出面都换成一样大的空画布。
    pub(super) fn replace_canvases(&mut self) {
        for surface in &mut self.surfaces {
            for canvas in std::iter::once(&mut surface.canvas).chain(surface.popups.values_mut()) {
                let (width, height) = (canvas.shown().width(), canvas.shown().height());
                *canvas = canvas.another(width, height);
            }
        }
    }

    pub(super) fn popup_pixel(&self, id: u64, x: i32, y: i32) -> [u8; 4] {
        self.surface().popups[&id]
            .shown()
            .rgba_at(x as u32, y as u32)
    }

    /// 窗口里某一点下面最深的那个节点的范围。
    pub(super) fn bounds_at(&self, x: f64, y: f64) -> Rect {
        let tree = self.tree();
        let path = tree.hit(crate::tree::Surface::Window, x, y);
        tree.bounds(*path.last().expect("点在窗口里"))
    }
}

impl<A: App> Harness<A> {
    pub(super) fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame();
        }
    }

    /// 像平台那样等到应用要的时间再画一帧（中间不画）。
    pub(super) fn wait_for_wakeup(&mut self) {
        let at = self
            .surfaces
            .iter()
            .filter_map(|surface| self.runtime.next_wakeup(surface.id))
            .min()
            .expect("有定时");
        self.now = self.now.max(at);
        self.frame();
    }

    /// 窗口改了大小：画布跟着换（之后第一帧整窗重画）。
    pub(super) fn resize(&mut self, width: u32, height: u32) {
        let canvas = &mut self.surface_mut().canvas;
        *canvas = canvas.another(width, height);
    }

    pub(super) fn wheel(&mut self, x: f64, y: f64, steps: f64) {
        self.send(InputEvent::Scroll {
            x,
            y,
            axis: Axis::Vertical,
            delta: ScrollDelta::Steps(steps),
        });
    }

    /// 画布上某个像素（预乘的 RGBA）。
    pub(super) fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        self.surface().canvas.shown().rgba_at(x as u32, y as u32)
    }

    /// 窗口底（不透明）上垫了一层 `layer` 以后，画布上的像素。
    pub(super) fn on_window(&self, layer: Color) -> [u8; 4] {
        let mut canvas = Canvas::new(1, 1);
        let pixel = canvas.bounds();
        let mut painting = canvas.painter(pixel);
        painting.clear(pixel, self.runtime.common.shared.theme.palette.window);
        painting.fill_rect(pixel, layer);
        drop(painting);
        canvas.rgba_at(0, 0)
    }

    /// 上一帧真正重画了的区域（不含挪像素的那块）。
    pub(super) fn repainted(&self) -> &Damage {
        &self.runtime.pane(self.target).repainted
    }
}

/// 弹出面排成一串，每块挂在前一块上：抓着输入的弹出面只能叠在最上面一块上、只能从最上面一块
/// 收，不这样合成器会断开连接。收起中的还在淡出时开新的菜单，也得先把它们收掉。
fn check_stacking(frame: usize, popups: &[tondo::Popup]) {
    for (index, popup) in popups.iter().enumerate() {
        let below = index.checked_sub(1).map(|below| popups[below].id);
        assert_eq!(
            popup.parent, below,
            "第 {frame} 帧：弹出面没排成一串：{popups:?}"
        );
    }
}

/// 一个面的一帧：变了的像素都报了，按区域画出来的和整面从头画的一样。
fn check(
    frame: usize,
    surface: &str,
    before: &[u8],
    canvas: &Canvas,
    damage: &Damage,
    reference: &Canvas,
) {
    let width = canvas.width();
    let pixels = |bytes: &[u8]| bytes.as_chunks::<4>().0.to_vec();
    for (index, (old, new)) in pixels(before)
        .iter()
        .zip(pixels(canvas.pixels()).iter())
        .enumerate()
    {
        if old != new {
            let (x, y) = (
                (index as u32 % width) as f64 + 0.5,
                (index as u32 / width) as f64 + 0.5,
            );
            assert!(
                damage.rects().iter().any(|rect| rect.contains(x, y)),
                "第 {frame} 帧{surface}：({x}, {y}) 变了却没报，报的是 {:?}",
                damage.rects()
            );
        }
    }
    if let Some(index) = pixels(canvas.pixels())
        .iter()
        .zip(pixels(reference.pixels()).iter())
        .position(|(got, wanted)| got != wanted)
    {
        panic!(
            "第 {frame} 帧{surface}：像素 ({}, {}) 和整面重画不一样",
            index as u32 % width,
            index as u32 / width
        );
    }
}
