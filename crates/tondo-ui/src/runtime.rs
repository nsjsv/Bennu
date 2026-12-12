//! 把一个 [`App`] 接到平台上：平台的输入变成控件的事件，状态变了重新生成描述、对上新旧、
//! 排版，再按自动算出的变化区域画。

use std::time::Instant;

use tondo::{
    Application, Axis, Backdrop, Canvas, Color, Damage, FrameContext, FrameStyle, InputEvent, Key,
    Modifiers, PointerShape, Rect, ScrollDelta, Size, Spring, SpringParams, TextSystem,
    WindowRequests,
};

use crate::tree::{NodeId, Surface, Tree};
use crate::units::Constraints;
use crate::widget::{Event, EventCx, Outcome, Shared, Status};
use crate::{App, Theme};

/// 刚从空闲醒来的第一帧按这么长推进动画：按真实间隔会是好几秒，按 0 则这一帧白画。
const FIRST_FRAME_SECONDS: f64 = 1.0 / 120.0;

/// 窗口透明时窗口底盖多浓：再淡字就看不清了，再浓又看不出后面。
const TRANSLUCENT_ALPHA: f32 = 0.72;

/// 往下弹的菜单离锚点空多少（逻辑像素）；子菜单往上挪这么多，和菜单的内边距一样。
const MENU_GAP: f32 = 6.0;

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
    /// 指针在哪个面上、在哪：内容在指针底下滚过去时，悬停要跟着换。
    pointer_surface: Surface,
    pointer: Option<(f64, f64)>,
    /// 画过的弹出面和画它时的大小：没画过、换了大小的要整面画。
    painted_popups: Vec<(NodeId, Size)>,
    /// 指针下面从根到最深的那一串节点。
    hovered: Vec<NodeId>,
    captured: Option<NodeId>,
    focused: Option<NodeId>,
    /// 对话框开着时把焦点挪进去之前它在哪：关了还回去。
    focus_before_dialog: Option<Option<NodeId>>,
    /// 现在按着的 Ctrl、Shift 这些（[`EventCx::modifiers`]）。
    modifiers: Modifiers,
    /// 要过剪贴板的控件：读到了交给它。
    paste_target: Option<NodeId>,
    /// 拖进来的东西里有哪几种，现在接着它的控件。
    dragging_in: Option<(tondo::TransferKinds, Option<NodeId>)>,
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
                pictures: Default::default(),
            },
            size: Size::default(),
            view_stale: true,
            full_repaint: true,
            theme_from: theme,
            theme_target: theme,
            theme_mix: Spring::new(1.0, SpringParams::FADE),
            pointer_surface: Surface::Window,
            pointer: None,
            painted_popups: Vec::new(),
            hovered: Vec::new(),
            captured: None,
            focused: None,
            focus_before_dialog: None,
            modifiers: Modifiers::default(),
            paste_target: None,
            dragging_in: None,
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
        self.tree
            .hit(Surface::Window, x, y)
            .last()
            .map(|id| self.tree.bounds(*id))
    }

    /// 弹出面 `id` 整面从头画到 `canvas` 上，不动记录（测试核对用，同 [`Self::paint_all`]）。
    pub fn paint_all_popup(&mut self, id: u64, canvas: &mut Canvas) {
        let bounds = canvas.bounds();
        self.tree.paint_popup(
            NodeId::from_bits(id),
            &mut canvas.painter(bounds),
            &mut self.shared,
        );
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
        self.trap_focus(now);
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
            scale: self.tree.surface_scale(self.tree.surface(id)),
            modifiers: self.modifiers,
            now,
            outcome: Outcome::default(),
        };
        let status = widget.event(event, &mut cx);
        let mut outcome = cx.outcome;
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
        if outcome.window.paste.is_some() {
            self.paste_target = Some(id);
        }
        if outcome.close_menus {
            self.close_menus(now);
        }
        // 拖出去以后指针归拖放管，松开不会再交回来：按住的这一下就此结束。
        if let Some(drag) = &mut outcome.window.drag {
            self.captured = None;
            let look = outcome.drag_look.unwrap_or(id);
            let count = match &drag.transfer {
                tondo::Transfer::Files(files) => files.len(),
                _ => 1,
            };
            drag.image = self
                .pointer
                .and_then(|pointer| self.tree.drag_image(look, pointer, count, &mut self.shared));
        }
        let requests = &mut self.requests;
        requests.begin_move |= outcome.window.begin_move;
        requests.close |= outcome.window.close;
        requests.paste = outcome.window.paste.or(requests.paste);
        requests.accept_drop = outcome.window.accept_drop.or(requests.accept_drop);
        requests.copy = outcome.window.copy.or(requests.copy.take());
        requests.drag = outcome.window.drag.or(requests.drag.take());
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
        let mut ours = std::mem::take(&mut self.requests);
        ours.close |= !self.app.keep_open();
        *requests = ours;
    }

    /// 拖着的东西停在 `(x, y)`：沿着指针下面那一串往上问谁能放；换了接着的控件，原来那个收到
    /// 离开。
    fn drag_over(&mut self, x: f64, y: f64, offered: tondo::TransferKinds, now: Instant) {
        let path = self.tree.hit(Surface::Window, x, y);
        let event = Event::DragOver { x, y, offered };
        let mut taker = None;
        for id in path.iter().rev() {
            if self.send(*id, &event, now) == Status::Handled {
                taker = Some(*id);
                break;
            }
        }
        if let Some((_, Some(previous))) =
            self.dragging_in.filter(|(_, previous)| *previous != taker)
        {
            if self.tree.contains(previous) {
                self.send(previous, &Event::DragLeft, now);
            }
        }
        self.dragging_in = Some((offered, taker));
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

    /// 收起最里层那个菜单（Esc）：交给开着它的控件。返回有没有开着的菜单。
    fn close_top_menu(&mut self, now: Instant) -> bool {
        let Some(menu) = self.tree.open_menu() else {
            return false;
        };
        if let Some(owner) = self.tree.parent(menu) {
            self.send(owner, &Event::Dismiss, now);
        }
        true
    }

    /// 收起所有菜单：交给开着最外层菜单的控件，子菜单跟着没了。返回有没有开着的菜单。
    fn close_menus(&mut self, now: Instant) -> bool {
        let roots = self.tree.root_menus();
        for menu in &roots {
            if let Some(owner) = self.tree.parent(*menu) {
                self.send(owner, &Event::Dismiss, now);
            }
        }
        !roots.is_empty()
    }

    /// 指针下面那一串（按指针现在所在的面）。
    fn hit(&self, x: f64, y: f64) -> Vec<NodeId> {
        self.tree.hit(self.pointer_surface, x, y)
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
                        let path = self.hit(x, y);
                        self.update_hover(path.clone(), now);
                        self.bubble(&path, &event, now);
                    }
                }
            }
            InputEvent::PointerLeft => {
                self.pointer = None;
                self.update_hover(Vec::new(), now);
            }
            // 菜单开着时在窗口上按一下（菜单的面都在窗口外面另算）只是把菜单收起来。
            InputEvent::PointerPressed { .. }
                if self.pointer_surface == Surface::Window && self.close_menus(now) => {}
            InputEvent::PointerPressed { x, y, button } => {
                let path = self.hit(x, y);
                self.bubble(&path, &Event::PointerPressed { x, y, button }, now);
            }
            InputEvent::PointerReleased { x, y, button } => {
                let event = Event::PointerReleased { x, y, button };
                match self.captured.take() {
                    Some(id) => {
                        self.send(id, &event, now);
                        self.update_hover(self.hit(x, y), now);
                    }
                    None => {
                        let path = self.hit(x, y);
                        self.bubble(&path, &event, now);
                    }
                }
            }
            InputEvent::Scroll { x, y, axis, delta } => {
                // 只有竖着滚的滚轮的鼠标，按着 Shift 转是横着滚。触控板本来就能横着滑，不换。
                let axis = match (axis, delta) {
                    (Axis::Vertical, ScrollDelta::Steps(_)) if self.modifiers.shift => {
                        Axis::Horizontal
                    }
                    _ => axis,
                };
                let path = self.hit(x, y);
                self.bubble(&path, &Event::Scroll { x, y, axis, delta }, now);
            }
            InputEvent::Key(input) if input.key == Key::Escape && self.close_top_menu(now) => {}
            // 对话框开着时 Esc 直接给它（关掉）：框里的输入框拿着焦点时也是按一下就关。
            InputEvent::Key(input)
                if input.key == Key::Escape && self.tree.open_dialog().is_some() =>
            {
                let dialog = self.tree.open_dialog().expect("刚看过开着");
                self.send(dialog, &Event::Key(input), now);
            }
            InputEvent::Key(input) => {
                // 菜单开着时键盘归最里层的菜单（上下选、回车点、左右进出子菜单）；对话框开着时归框里
                // 拿着焦点的，没有就归对话框（Esc、回车），背后的快捷键不响。
                let dialog = self.tree.open_dialog();
                let target = self.tree.open_menu().or(match dialog {
                    Some(dialog) => self
                        .focused
                        .filter(|id| self.tree.is_within(*id, dialog))
                        .or(Some(dialog)),
                    None => self.focused,
                });
                let path = target.map(|id| self.tree.path_to(id)).unwrap_or_default();
                if self.bubble(&path, &Event::Key(input.clone()), now) == Status::Handled {
                    return self.hand_over(requests);
                }
                if dialog.is_none() && self.app.shortcut(&input) {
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
            InputEvent::Modifiers(modifiers) => self.modifiers = modifiers,
            InputEvent::KeyboardFocus(_) => {}
            InputEvent::Pasted(transfer) => {
                let target = self
                    .paste_target
                    .take()
                    .filter(|id| self.tree.contains(*id))
                    .or(self.focused);
                if let Some(id) = target {
                    self.send(id, &Event::Pasted(transfer), now);
                }
            }
            InputEvent::DragEntered { x, y, offered } => self.drag_over(x, y, offered, now),
            InputEvent::DragMoved { x, y } => {
                let offered = self
                    .dragging_in
                    .map(|(offered, _)| offered)
                    .unwrap_or_default();
                self.drag_over(x, y, offered, now);
            }
            InputEvent::DragLeft => {
                if let Some((_, Some(taker))) = self.dragging_in.take() {
                    if self.tree.contains(taker) {
                        self.send(taker, &Event::DragLeft, now);
                    }
                }
            }
            InputEvent::Dropped { x, y, transfer } => {
                self.dragging_in = None;
                let path = self.tree.hit(Surface::Window, x, y);
                self.bubble(&path, &Event::Drop { x, y, transfer }, now);
            }
            // 没了、收起中的弹出面也照样记着：指针在它上面时什么都点不到，不能当成在窗口上。
            InputEvent::PointerSurface(popup) => {
                self.pointer_surface = popup
                    .map(NodeId::from_bits)
                    .map_or(Surface::Window, Surface::Popup);
            }
            InputEvent::PopupClosed(_) => {
                self.close_menus(now);
            }
            InputEvent::PopupPlaced { id, x, y } => {
                self.tree.set_popup_origin(NodeId::from_bits(id), (x, y));
            }
            InputEvent::PopupScaled { id, scale } => {
                self.tree
                    .set_popup_scale(NodeId::from_bits(id), scale as f32);
            }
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
                let path = self.hit(x, y);
                if path != self.hovered {
                    self.update_hover(path, frame.now);
                }
            }
        }
        // 还没交给平台画过的弹出面：攒着的变化没用，第一次总是整面画。
        let fresh: Vec<NodeId> = self
            .tree
            .popups()
            .iter()
            .map(|popup| popup.float)
            .filter(|float| {
                !self
                    .painted_popups
                    .iter()
                    .any(|(painted, _)| painted == float)
            })
            .collect();
        for float in fresh {
            self.tree.mark_painted(Surface::Popup(float));
        }
        let tree = &self.tree;
        self.painted_popups
            .retain(|(float, _)| tree.popups().iter().any(|popup| popup.float == *float));
        if self.full_repaint {
            self.full_repaint = false;
            self.painted_popups.clear();
            self.tree.mark_painted(Surface::Window);
            let bounds = canvas.bounds();
            self.paint_region(canvas, bounds);
            damage.add(bounds);
            #[cfg(test)]
            {
                self.repainted = damage.clone();
            }
            return;
        }
        let repaint = self.tree.take_damage(Surface::Window);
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

    fn popups(&self) -> Vec<tondo::Popup> {
        self.tree
            .popups()
            .iter()
            .map(|popup| {
                let gap = (MENU_GAP * self.tree.surface_scale(popup.parent)).round() as i32;
                tondo::Popup {
                    id: popup.float.to_bits(),
                    parent: match popup.parent {
                        Surface::Window => None,
                        Surface::Popup(float) => Some(float.to_bits()),
                    },
                    anchor: popup.anchor,
                    side: popup.side,
                    // 往下弹的离锚点空一点；子菜单往上挪菜单的内边距，第一项和那一行对齐。
                    offset: match popup.side {
                        tondo::PopupSide::Below => (0, gap),
                        tondo::PopupSide::Beside => (0, -gap),
                    },
                    size: popup.size,
                    body: popup.body,
                    scale: f64::from(popup.scale),
                    closing: !self.tree.contains(popup.float),
                }
            })
            .collect()
    }

    fn paint_popup(&mut self, id: u64, canvas: &mut Canvas, damage: &mut Damage) {
        let float = NodeId::from_bits(id);
        if !self.tree.popups().iter().any(|popup| popup.float == float) {
            return;
        }
        let surface = Surface::Popup(float);
        let size = Size {
            width: canvas.width(),
            height: canvas.height(),
        };
        if !self.painted_popups.contains(&(float, size)) {
            self.painted_popups.retain(|(painted, _)| *painted != float);
            self.painted_popups.push((float, size));
            self.tree.mark_painted(surface);
            let bounds = canvas.bounds();
            self.tree
                .paint_popup(float, &mut canvas.painter(bounds), &mut self.shared);
            damage.add(bounds);
            return;
        }
        let repaint = self.tree.take_damage(surface);
        for blit in &repaint.blits {
            canvas.shift_rows(blit.area, blit.dy);
            damage.add(blit.area);
        }
        for region in repaint.regions.rects() {
            self.tree
                .paint_popup(float, &mut canvas.painter(*region), &mut self.shared);
        }
        damage.extend(&repaint.regions);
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

#[path = "runtime_focus.rs"]
mod focus;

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

#[cfg(test)]
#[path = "media_tests.rs"]
mod media_tests;

#[cfg(test)]
#[path = "text_tests.rs"]
mod text_tests;

#[cfg(test)]
#[path = "menu_tests.rs"]
mod menu_tests;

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
#[path = "split_tests.rs"]
mod split_tests;

#[cfg(test)]
#[path = "dialog_tests.rs"]
mod dialog_tests;

#[cfg(test)]
#[path = "ring_tests.rs"]
mod ring_tests;

#[cfg(test)]
#[path = "group_tests.rs"]
mod group_tests;

#[cfg(test)]
#[path = "glow_tests.rs"]
mod glow_tests;
