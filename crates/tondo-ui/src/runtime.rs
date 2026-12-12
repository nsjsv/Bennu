//! 把一个 [`App`] 接到平台上：平台的输入变成控件的事件，状态变了重新生成描述、对上新旧、
//! 排版，再按自动算出的变化区域画。

use std::time::Instant;

use tondo::{
    Application, Backdrop, Canvas, Color, Damage, FrameContext, FrameStyle, InputEvent, Key,
    PointerShape, Rect, Size, Spring, SpringParams, TextSystem, WindowRequests,
};

use crate::tree::{NodeId, Tree};
use crate::units::Constraints;
use crate::widget::{Event, EventCx, Outcome, Shared, Status};
use crate::{App, Theme};

/// 刚从空闲醒来的第一帧按这么长推进动画：按真实间隔会是好几秒，按 0 则这一帧白画。
const FIRST_FRAME_SECONDS: f64 = 1.0 / 120.0;

/// 窗口透明时窗口底盖多浓：再淡字就看不清了，再浓又看不出后面。
const TRANSLUCENT_ALPHA: f32 = 0.72;

pub struct Runtime<A: App> {
    app: A,
    tree: Tree<A>,
    shared: Shared,
    size: Size,
    /// 应用状态改过、还没重新生成描述。
    view_stale: bool,
    full_repaint: bool,
    /// 换主题时从哪套过渡到哪套，走到几成。
    theme_from: Theme,
    theme_target: Theme,
    theme_mix: Spring,
    /// 指针在哪：内容在指针底下滚过去时，悬停要跟着换。
    pointer: Option<(f64, f64)>,
    /// 指针下面从根到最深的那一串节点。
    hovered: Vec<NodeId>,
    captured: Option<NodeId>,
    focused: Option<NodeId>,
    /// 控件定的时间，每个控件一个（[`EventCx::wake_after`]）。
    timers: Vec<(NodeId, Instant)>,
    /// 控件对窗口的请求，交给平台前先攒着。
    requests: WindowRequests,
    last_tick: Option<Instant>,
    /// 上一帧真正重画了的区域，测试拿它确认滚动时挪了像素、没整块重画。
    #[cfg(test)]
    repainted: Damage,
    /// 测试按帧推时间，输入也要按同一个钟，定时才对得上。
    #[cfg(test)]
    test_clock: Option<Instant>,
}

impl<A: App> Runtime<A> {
    pub fn new(app: A) -> Self {
        let theme = app.theme();
        let window = window_color(&app, &theme);
        Self {
            app,
            tree: Tree::default(),
            shared: Shared {
                text: TextSystem::new(),
                theme,
                scale: 1.0,
                window,
            },
            size: Size::default(),
            view_stale: true,
            full_repaint: true,
            theme_from: theme,
            theme_target: theme,
            theme_mix: Spring::new(1.0, SpringParams::FADE),
            pointer: None,
            hovered: Vec::new(),
            captured: None,
            focused: None,
            timers: Vec::new(),
            requests: WindowRequests::default(),
            last_tick: None,
            #[cfg(test)]
            repainted: Damage::default(),
            #[cfg(test)]
            test_clock: None,
        }
    }

    pub fn app(&self) -> &A {
        &self.app
    }

    /// 某一种控件按树的顺序都在哪（测试按种类找控件用）：`bounds_of::<Segmented<App>>()`。
    pub fn bounds_of<W: 'static>(&self) -> Vec<Rect> {
        let found = self.tree.collect(|widget| widget.as_any().is::<W>());
        found.into_iter().map(|id| self.tree.bounds(id)).collect()
    }

    /// 窗口里某一点下面最深的那个控件的范围（测试按位置找控件用）。
    pub fn bounds_at(&self, x: f64, y: f64) -> Option<Rect> {
        self.tree.hit(x, y).last().map(|id| self.tree.bounds(*id))
    }

    /// 整窗从头画到 `canvas` 上，不动「上次画到哪」的记录：测试拿它核对增量画出来的画面。
    pub fn paint_all(&mut self, canvas: &mut Canvas) {
        let bounds = canvas.bounds();
        self.tree
            .paint_everything(&mut canvas.painter(bounds), &mut self.shared);
    }

    /// 重新生成描述、对上新旧；换了主题从现在的样子渐变过去。已经不在树上的悬停、按住、焦点丢掉。
    fn rebuild(&mut self, now: Instant) {
        self.view_stale = false;
        let theme = self.app.theme();
        if theme != self.theme_target {
            self.theme_from = self.shared.theme;
            self.theme_target = theme;
            self.theme_mix.jump_to(0.0);
            self.theme_mix.set_target(1.0);
        }
        self.refresh_colors();
        let element = self.app.view();
        self.tree.reconcile_root(element, &self.app);
        self.forget_removed();
        self.settle_focus(now);
    }

    /// 节点会在重新生成描述和排版（列表滚走的行、收起的菜单）时删掉：悬停、按住、焦点、定时
    /// 里记着的删掉的节点一并丢掉。
    fn forget_removed(&mut self) {
        let tree = &self.tree;
        self.hovered.retain(|id| tree.contains(*id));
        self.captured = self.captured.filter(|id| tree.contains(*id));
        self.focused = self.focused.filter(|id| tree.contains(*id));
        self.timers.retain(|(id, _)| tree.contains(*id));
    }

    /// 主题（过渡中按走到的那一步）和窗口底色定下来；变了整窗重画。
    fn refresh_colors(&mut self) {
        let theme = self
            .theme_from
            .mix(&self.theme_target, self.theme_mix.value() as f32);
        let window = window_color(&self.app, &theme);
        if theme != self.shared.theme || window != self.shared.window {
            self.shared.theme = theme;
            self.shared.window = window;
            self.full_repaint = true;
        }
    }

    /// 把一个事件交给某个节点的控件，执行它要的事（改应用、抓指针、要焦点、重画、定时）。
    fn send(&mut self, id: NodeId, event: &Event, now: Instant) -> Status {
        let mut widget = self.tree.take_widget(id);
        let mut cx = EventCx {
            app: &mut self.app,
            tree: &self.tree,
            node: id,
            scale: self.shared.scale,
            now,
            outcome: Outcome::default(),
        };
        let status = widget.event(event, &mut cx);
        let outcome = cx.outcome;
        self.tree.put_widget(id, widget);
        self.tree.apply(id, outcome.change);
        self.tree.start_animating(id);
        self.view_stale |= outcome.app_changed;
        if outcome.capture {
            self.captured = Some(id);
        }
        self.settle_focus(now);
        if let Some(at) = outcome.wake {
            self.timers.retain(|(timer, _)| *timer != id);
            self.timers.push((id, at));
        }
        self.requests.begin_move |= outcome.window.begin_move;
        self.requests.close |= outcome.window.close;
        status
    }

    /// 从 `path` 最深的节点往上交，直到有控件用掉它。
    fn bubble(&mut self, path: &[NodeId], event: &Event, now: Instant) -> Status {
        for id in path.iter().rev() {
            if self.send(*id, event, now) == Status::Handled {
                return Status::Handled;
            }
        }
        Status::Ignored
    }

    /// 控件攒下的窗口请求交给平台；应用不想开着了就关窗口。
    fn hand_over(&mut self, requests: &mut WindowRequests) {
        requests.begin_move |= std::mem::take(&mut self.requests.begin_move);
        requests.close |= std::mem::take(&mut self.requests.close) || !self.app.keep_open();
    }

    /// 到点的定时交给各自的控件。
    fn fire_timers(&mut self, now: Instant) {
        let (due, waiting): (Vec<_>, Vec<_>) = self.timers.iter().partition(|(_, at)| *at <= now);
        self.timers = waiting;
        for (id, _) in due {
            if self.tree.contains(id) {
                self.send(id, &Event::Wake, now);
            }
        }
    }

    /// 菜单开着时，在它外面按指针、按 Esc 只是让它收起来，交给开着它的控件。
    fn dismiss_menu(&mut self, outside: impl FnOnce(Rect) -> bool, now: Instant) -> bool {
        let Some(menu) = self.tree.open_menu() else {
            return false;
        };
        if !outside(self.tree.bounds(menu)) {
            return false;
        }
        if let Some(owner) = self.tree.parent(menu) {
            self.send(owner, &Event::Dismiss, now);
        }
        true
    }

    fn update_hover(&mut self, path: Vec<NodeId>, now: Instant) {
        let left: Vec<NodeId> = self
            .hovered
            .iter()
            .copied()
            .filter(|id| !path.contains(id))
            .collect();
        let entered: Vec<NodeId> = path
            .iter()
            .copied()
            .filter(|id| !self.hovered.contains(id))
            .collect();
        self.hovered = path;
        for id in left {
            self.send(id, &Event::Hovered(false), now);
        }
        for id in entered {
            self.send(id, &Event::Hovered(true), now);
        }
    }

    /// 照控件的请求换焦点：要的给它，交出的（得是它有焦点才算）收回。
    fn settle_focus(&mut self, now: Instant) {
        for (id, wanted) in self.tree.take_focus_requests() {
            if !self.tree.contains(id) {
                continue;
            }
            if wanted {
                self.set_focus(Some(id), now);
            } else if self.focused == Some(id) {
                self.set_focus(None, now);
            }
        }
    }

    fn set_focus(&mut self, next: Option<NodeId>, now: Instant) {
        if self.focused == next {
            return;
        }
        if let Some(previous) = std::mem::replace(&mut self.focused, next) {
            self.send(previous, &Event::Focused(false), now);
        }
        if let Some(next) = next {
            self.send(next, &Event::Focused(true), now);
        }
    }

    /// Tab / Shift+Tab：按树的顺序换到下一个、上一个能拿焦点的控件。
    fn cycle_focus(&mut self, backwards: bool, now: Instant) {
        let order = self.tree.focusable();
        if order.is_empty() {
            return;
        }
        let current = self
            .focused
            .and_then(|id| order.iter().position(|candidate| *candidate == id));
        let next = match (current, backwards) {
            (Some(index), false) => (index + 1) % order.len(),
            (Some(index), true) => (index + order.len() - 1) % order.len(),
            (None, false) => 0,
            (None, true) => order.len() - 1,
        };
        self.set_focus(Some(order[next]), now);
    }

    fn paint_region(&mut self, canvas: &mut Canvas, region: Rect) {
        self.tree
            .paint(&mut canvas.painter(region), &mut self.shared);
    }
}

impl<A: App> Application for Runtime<A> {
    fn configure(&mut self, size: Size, scale: f64) {
        let scale = scale as f32;
        if size == self.size && scale == self.shared.scale {
            return;
        }
        if scale != self.shared.scale {
            self.shared.scale = scale;
            self.tree.invalidate_layout();
        }
        self.size = size;
        self.tree.invalidate_layout();
        self.full_repaint = true;
    }

    fn input(&mut self, event: InputEvent, requests: &mut WindowRequests) {
        #[cfg(test)]
        let now = self.test_clock.unwrap_or_else(Instant::now);
        #[cfg(not(test))]
        let now = Instant::now();
        self.fire_timers(now);
        if self.view_stale {
            self.rebuild(now);
        }
        match event {
            InputEvent::PointerMoved { x, y } => {
                self.pointer = Some((x, y));
                let event = Event::PointerMoved { x, y };
                // 按住拖动时悬停不换：拖出按钮、拖滚动条时，按住的那个一直亮着。
                match self.captured {
                    Some(id) => {
                        self.send(id, &event, now);
                    }
                    None => {
                        let path = self.tree.hit(x, y);
                        self.update_hover(path.clone(), now);
                        self.bubble(&path, &event, now);
                    }
                }
            }
            InputEvent::PointerLeft => {
                self.pointer = None;
                self.update_hover(Vec::new(), now);
            }
            InputEvent::PointerPressed { x, y, button } => {
                if !self.dismiss_menu(|menu| !menu.contains(x, y), now) {
                    let path = self.tree.hit(x, y);
                    self.bubble(&path, &Event::PointerPressed { x, y, button }, now);
                }
            }
            InputEvent::PointerReleased { x, y, button } => {
                let event = Event::PointerReleased { x, y, button };
                match self.captured.take() {
                    Some(id) => {
                        self.send(id, &event, now);
                        self.update_hover(self.tree.hit(x, y), now);
                    }
                    None => {
                        let path = self.tree.hit(x, y);
                        self.bubble(&path, &event, now);
                    }
                }
            }
            InputEvent::Scroll { x, y, delta } => {
                let path = self.tree.hit(x, y);
                self.bubble(&path, &Event::Scroll { x, y, delta }, now);
            }
            InputEvent::Key(input)
                if input.key == Key::Escape && self.dismiss_menu(|_| true, now) => {}
            InputEvent::Key(input) => {
                let path = self
                    .focused
                    .map(|id| self.tree.path_to(id))
                    .unwrap_or_default();
                if self.bubble(&path, &Event::Key(input.clone()), now) == Status::Handled {
                    return self.hand_over(requests);
                }
                if self.app.shortcut(&input) {
                    self.view_stale = true;
                } else if input.key == Key::Tab {
                    self.cycle_focus(input.modifiers.shift, now);
                }
            }
            InputEvent::Ime(input) => {
                if let Some(id) = self.focused {
                    self.send(id, &Event::Ime(input), now);
                }
            }
            InputEvent::KeyboardFocus(_) => {}
        }
        self.hand_over(requests);
    }

    fn wants_frame(&self) -> bool {
        self.view_stale
            || self.full_repaint
            || self.tree.needs_layout()
            || self.tree.has_damage()
            || self.tree.is_animating()
            || !self.theme_mix.is_settled()
            || self.app.ticking()
    }

    fn paint(&mut self, frame: FrameContext, canvas: &mut Canvas, damage: &mut Damage) {
        self.fire_timers(frame.now);
        let seconds = self.last_tick.map_or(FIRST_FRAME_SECONDS, |last| {
            frame.now.duration_since(last).as_secs_f64()
        });
        for (id, delay) in self.tree.animate(seconds) {
            self.timers.retain(|(timer, _)| *timer != id);
            self.timers.push((id, frame.now + delay));
        }
        let theming = !self.theme_mix.is_settled();
        if theming {
            self.theme_mix.step(seconds);
            self.refresh_colors();
        }
        self.last_tick =
            (self.tree.is_animating() || !self.theme_mix.is_settled()).then_some(frame.now);
        if self.app.ticking() {
            self.app.tick(frame.now);
            self.view_stale = true;
        }
        if self.view_stale {
            self.rebuild(frame.now);
        }
        if self.tree.needs_layout() {
            let constraints = Constraints::tight(self.size.width as f32, self.size.height as f32);
            self.tree
                .layout_root(constraints, &mut self.shared, &self.app);
            self.forget_removed();
            // 内容在不动的指针底下挪了（滚动、展开），悬停跟着换到现在指针下面的那个。
            if let (Some((x, y)), None) = (self.pointer, self.captured) {
                let path = self.tree.hit(x, y);
                if path != self.hovered {
                    self.update_hover(path, frame.now);
                }
            }
        }
        let scale = self.shared.scale;
        if self.full_repaint {
            self.full_repaint = false;
            self.tree.mark_all_painted(scale);
            let bounds = canvas.bounds();
            self.paint_region(canvas, bounds);
            damage.add(bounds);
            #[cfg(test)]
            {
                self.repainted = damage.clone();
            }
            return;
        }
        let repaint = self.tree.take_damage(scale);
        for blit in &repaint.blits {
            canvas.shift_rows(blit.area, blit.dy);
            damage.add(blit.area);
        }
        for region in repaint.regions.rects() {
            self.paint_region(canvas, *region);
        }
        damage.extend(&repaint.regions);
        #[cfg(test)]
        {
            self.repainted = repaint.regions;
        }
    }

    fn text_cursor(&self) -> Option<Rect> {
        let id = self.focused?;
        self.tree.widget(id).text_cursor(self.tree.bounds(id))
    }

    fn pointer_shape(&self) -> PointerShape {
        self.hovered
            .iter()
            .rev()
            .map(|id| self.tree.widget(*id).pointer_shape())
            .find(|shape| *shape != PointerShape::Default)
            .unwrap_or(PointerShape::Default)
    }

    fn next_wakeup(&self) -> Option<Instant> {
        self.timers.iter().map(|(_, at)| *at).min()
    }

    fn backdrop(&self) -> Backdrop {
        self.app.backdrop()
    }

    /// 窗口的边和阴影跟着主题走，换主题时和画面一起渐变。
    fn frame_style(&self) -> FrameStyle {
        let theme = &self.shared.theme;
        FrameStyle {
            radius: theme.radius.window,
            border: theme.palette.frame_border,
            shadow: theme.palette.frame_shadow,
        }
    }
}

/// 窗口底清成什么颜色：主题的窗口色，透明窗口带上透明度。
fn window_color<A: App>(app: &A, theme: &crate::Theme) -> Color {
    match app.backdrop() {
        Backdrop::Opaque => theme.palette.window,
        Backdrop::Translucent | Backdrop::Blurred => {
            theme.palette.window.with_alpha(TRANSLUCENT_ALPHA)
        }
    }
}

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
#[path = "controls_tests.rs"]
mod controls_tests;

#[cfg(test)]
#[path = "overlay_tests.rs"]
mod overlay_tests;
