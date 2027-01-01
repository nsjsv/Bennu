//! 一个窗口里的事：把事件交给控件、执行它们要的，悬停、定时、拖进来的东西，推动画、排版、按变化
//! 区域画。

use std::time::Instant;

use tondo::{
    accesskit, Damage, PaintTarget, PointerShape, Rect, Size, Window, WindowRequests, WindowState,
};

use super::{Common, Frames, IncomingDrag, Pane, FIRST_FRAME_SECONDS};
use crate::tree::{NodeId, Surface, Tree};
use crate::units::Constraints;
use crate::widget::{access_target, Event, EventCx, Outcome, Pressed, Status};
use crate::{App, Theme};

/// 键盘打开的菜单没有对着的一项时，离控件左上角这么远（逻辑像素）。
const MENU_INSET: f32 = 48.0;

/// 一个动作最多分几段接着走：悬停底先伸出一截、滑过去、回来合上。
const LANDING_STAGES: usize = 3;

impl<A: App> Pane<A> {
    pub(super) fn new(window: &Window, theme: &Theme) -> Self {
        Self {
            id: window.id,
            listed: true,
            title: window.title.clone(),
            backdrop: window.backdrop,
            grounds: theme.palette.grounds(window.backdrop),
            tree: Tree::default(),
            size: Size::default(),
            scale: 1.0,
            screen: None,
            full_repaint: true,
            pointer_surface: Surface::Window,
            pointer: None,
            painted_popups: Vec::new(),
            hovered: Vec::new(),
            captured: None,
            carry: None,
            focused: None,
            keyboard_due: false,
            focus_shown: false,
            driver: super::focus::Driver::Pointer,
            reveal_pending: false,
            caret_to_reveal: None,
            focus_before_dialog: None,
            frames: Frames::default(),
            window_state: WindowState::default(),
            paste_target: None,
            app_reads: false,
            press_keeps_focus: false,
            dragging_in: None,
            timers: Vec::new(),
            requests: WindowRequests::default(),
            last_tick: None,
            access_stale: true,
            glow: crate::glow::Glow::new(),
            glow_home: None,
            painted_glow: None,
            #[cfg(test)]
            repainted: Damage::default(),
        }
    }

    /// 窗口底、内容那张纸照主题和窗口现在透不透明定下来；变了的整窗重画。
    pub(super) fn refresh_grounds(&mut self, theme: &Theme) {
        let backdrop = self.backdrop.shown(self.window_state);
        let grounds = theme.palette.grounds(backdrop);
        self.full_repaint |= grounds != self.grounds;
        self.grounds = grounds;
    }

    pub(super) fn configure(&mut self, size: Size, scale: f32) {
        if size == self.size && scale == self.scale {
            return;
        }
        // 悬停底按旧缩放的像素记着自己在哪，换了缩放对不上：从头来，直接出现在该在的地方。
        if scale != self.scale {
            self.glow = crate::glow::Glow::new();
        }
        self.scale = scale;
        self.size = size;
        self.tree.invalidate_layout();
        self.full_repaint = true;
    }

    /// 重新生成描述、对上新旧。已经不在树上的悬停、按住、焦点丢掉。
    pub(super) fn rebuild(&mut self, common: &mut Common<A>, now: Instant) {
        if !self.listed {
            return;
        }
        let element = common.app.view(self.id);
        let shown = self.shown_path();
        self.tree.reconcile_root(element, &common.app);
        self.access_stale = true;
        self.find_glow_home();
        self.forget_removed();
        self.reshow(common, shown, now);
        self.settle_focus(common, now);
        self.trap_focus(common, now);
    }

    /// 节点会在重新生成描述和排版（列表滚走的行、收起的菜单）时删掉：悬停、按住、焦点、定时
    /// 里记着的删掉的节点一并丢掉。按住的落进了退场中的子树（还画着、不能再碰）也丢掉。
    fn forget_removed(&mut self) {
        let tree = &self.tree;
        self.hovered.retain(|id| tree.contains(*id));
        self.captured = self
            .captured
            .filter(|id| tree.contains(*id) && !tree.is_inert(*id));
        // 按住的没了，拖着的也就没了；接着的没了，下一次挪动重新找。
        self.carry = self
            .carry
            .filter(|_| self.captured.is_some())
            .map(|carry| carry.forget_removed(tree));
        self.focused = self.focused.filter(|id| tree.contains(*id));
        self.timers.retain(|(id, _)| tree.contains(*id));
    }

    /// 拿着焦点的控件进了退场中的子树（收起的编辑区里正打着字的框）：焦点交出来，它照常收到失去焦点，
    /// 不再闪光标。悬停由排完版重新找指针下面的那一次交出（找的时候跳过退场中的）。
    fn release_inert_focus(&mut self, common: &mut Common<A>, now: Instant) {
        let tree = &self.tree;
        if self
            .focused
            .is_some_and(|id| tree.contains(id) && tree.is_inert(id))
        {
            self.set_focus(common, None, now);
        }
    }

    /// 要关这个窗口：交给应用；应用没接（只有一个窗口的程序）就退出程序。
    pub(super) fn close(&mut self, common: &mut Common<A>) {
        common.view_stale = true;
        if !common.app.close(self.id) {
            self.requests.quit = true;
        }
    }

    /// 把一个事件交给某个节点的控件，执行它要的事（改应用、抓指针、要焦点、重画、定时）。
    pub(super) fn send(
        &mut self,
        common: &mut Common<A>,
        id: NodeId,
        event: &Event,
        now: Instant,
    ) -> Status {
        let mut widget = self.tree.take_widget(id);
        let mut cx = EventCx {
            app: &mut common.app,
            text: &mut common.shared.text,
            theme: &common.shared.theme,
            tree: &self.tree,
            node: id,
            focused: self.focused,
            scale: self.tree.surface_scale(self.tree.surface(id)),
            modifiers: common.modifiers,
            pointer_at: self.pointer,
            drag_at: self.dragging_in.map(|drag| drag.at),
            double_click: common.double_click,
            caret_blink: common.caret_blink,
            window_state: self.window_state,
            now,
            outcome: Outcome::default(),
        };
        let status = widget.event(event, &mut cx);
        let mut outcome = cx.outcome;
        self.tree.put_widget(id, widget);
        self.tree.apply(id, outcome.change);
        self.tree.start_animating(id);
        common.view_stale |= outcome.app_changed;
        if outcome.capture {
            self.captured = Some(id);
        }
        if outcome.carry {
            self.carry.get_or_insert_default();
        }
        self.press_keeps_focus |= outcome.keep_focus;
        if outcome.reveal_caret {
            self.caret_to_reveal = Some(id);
        }
        if let Some(distance) = outcome.scroll_by {
            self.tree.scroll_by(id, distance);
        }
        self.settle_focus(common, now);
        if let Some(at) = outcome.wake {
            self.timers.retain(|(timer, _)| *timer != id);
            self.timers.push((id, at));
        }
        if outcome.window.paste.is_some() || outcome.window.paste_primary.is_some() {
            self.paste_target = Some(id);
        }
        // 菜单挂在开它的控件下面（浮层）：往上交给第一个接的，菜单收起之前交。
        if let Some(command) = outcome.owner_command {
            let mut owner = self.tree.parent(id);
            while let Some(at) = owner {
                if self.send(common, at, &Event::Command(command), now) == Status::Handled {
                    break;
                }
                owner = self.tree.parent(at);
            }
        }
        if outcome.close_menus {
            self.close_menus(common, now);
        }
        if outcome.close_window {
            self.close(common);
        }
        // 拖出去以后指针归拖放管，松开不会再交回来：按住的这一下就此结束。
        if let Some(drag) = &mut outcome.window.drag {
            self.captured = None;
            self.carry = None;
            let look = outcome.drag_look.unwrap_or(id);
            let count = match &drag.transfer {
                tondo::Transfer::Files(files) | tondo::Transfer::OwnFiles(files) => files.count(),
                _ => 1,
            };
            // 控件自己画了跟着指针的图（编辑器里拖出去的那几个字）就用它。
            if drag.image.is_none() {
                drag.image = self.pointer.and_then(|pointer| {
                    self.tree
                        .drag_image(look, pointer, count, &mut common.shared)
                });
            }
        }
        let requests = &mut self.requests;
        requests.window = outcome.window.window.or(requests.window);
        requests.paste = outcome.window.paste.or(requests.paste);
        requests.paste_primary = outcome.window.paste_primary.or(requests.paste_primary);
        requests.paste_format = outcome.window.paste_format.or(requests.paste_format);
        requests.primary = outcome.window.primary.or(requests.primary.take());
        requests.accept_drop = outcome.window.accept_drop.or(requests.accept_drop);
        requests.copy = outcome.window.copy.or(requests.copy.take());
        requests.drag = outcome.window.drag.or(requests.drag.take());
        status
    }

    /// 从 `path` 最深的节点往上交，直到有控件用掉它。
    pub(super) fn bubble(
        &mut self,
        common: &mut Common<A>,
        path: &[NodeId],
        event: &Event,
        now: Instant,
    ) -> Status {
        for id in path.iter().rev() {
            if self.send(common, *id, event, now) == Status::Handled {
                return Status::Handled;
            }
        }
        Status::Ignored
    }

    /// 应用自己要这个窗口做的事：读剪贴板、交键盘、开菜单。输入之后、后台的活交回来之后都问一遍。
    pub(super) fn serve_app(&mut self, common: &mut Common<A>, now: Instant) {
        if let Some(read) = common.app.clipboard_read(self.id) {
            self.read_for_app(read);
        }
        if common.app.take_keyboard(self.id) {
            self.keyboard_due = true;
            self.settle_focus(common, now);
        }
        if common.app.keyboard_menu(self.id) {
            self.open_menu_for_focus(common, now);
        }
        if let (Some(key), Some(target)) = (common.app.key_instead(self.id), self.focused) {
            let path = self.tree.path_to(target);
            self.key_along(common, &path, &key, now);
        }
    }

    /// 从键盘打开拿着焦点的那个控件的右键菜单；没有控件拿着焦点就没有菜单可开。
    pub(super) fn open_menu_for_focus(&mut self, common: &mut Common<A>, now: Instant) {
        let Some(target) = self.focused else {
            return;
        };
        let bounds = self.tree.bounds(target);
        let scale = self.tree.surface_scale(self.tree.surface(target));
        let (x, y) = self
            .tree
            .widget(target)
            .menu_anchor(bounds, scale)
            .unwrap_or_else(|| {
                let inset = f64::from(MENU_INSET * scale);
                (f64::from(bounds.x) + inset, f64::from(bounds.y) + inset)
            });
        let path = self.tree.path_to(target);
        self.bubble(common, &path, &Event::MenuKey { x, y }, now);
    }

    /// 拖着的东西停在 `(x, y)`：沿着指针下面那一串往上问谁能放；换了接着的控件，原来那个收到
    /// 离开。能不能放每次重新问：排完版重问时说的（平台那时没在等回话）不能留到下一次挪动。
    pub(super) fn drag_over(
        &mut self,
        common: &mut Common<A>,
        (x, y): (f64, f64),
        (offered, origin): (tondo::TransferKinds, tondo::DragOrigin),
        now: Instant,
    ) {
        self.requests.accept_drop = None;
        let path = self.tree.hit(Surface::Window, x, y);
        let event = Event::DragOver {
            x,
            y,
            offered,
            origin,
        };
        let mut taker = None;
        for id in path.iter().rev() {
            if self.send(common, *id, &event, now) == Status::Handled {
                taker = Some(*id);
                break;
            }
        }
        if let Some(previous) = self
            .dragging_in
            .and_then(|drag| drag.taker)
            .filter(|previous| Some(*previous) != taker)
        {
            if self.tree.contains(previous) {
                self.send(common, previous, &Event::DragLeft, now);
            }
        }
        let drag = IncomingDrag {
            offered,
            origin,
            at: (x, y),
            taker,
        };
        self.set_dragging_in(common, Some(drag));
    }

    /// 拖进来的东西换了：进来、走了的时候整窗重排，排版时看有没有拖着东西进来的
    /// （[`crate::widget::LayoutCx::incoming_drag`]）跟着变样子；也告诉应用。
    pub(super) fn set_dragging_in(&mut self, common: &mut Common<A>, drag: Option<IncomingDrag>) {
        if self.dragging_in.is_some() != drag.is_some() {
            self.tree.invalidate_layout();
            let dragged = drag.map(|drag| (drag.offered, drag.origin));
            common.app.dragged_in(self.id, dragged);
            common.view_stale = true;
        }
        self.dragging_in = drag;
    }

    /// 到点的定时交给各自的控件。
    pub(super) fn fire_timers(&mut self, common: &mut Common<A>, now: Instant) {
        let (due, waiting): (Vec<_>, Vec<_>) = self.timers.iter().partition(|(_, at)| *at <= now);
        self.timers = waiting;
        for (id, _) in due {
            if self.tree.contains(id) {
                self.send(common, id, &Event::Wake, now);
            }
        }
    }

    /// 指针下面那一串（按指针现在所在的面）。
    pub(super) fn hit(&self, x: f64, y: f64) -> Vec<NodeId> {
        self.tree.hit(self.pointer_surface, x, y)
    }

    pub(super) fn update_hover(&mut self, common: &mut Common<A>, path: Vec<NodeId>, now: Instant) {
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
            self.send(common, id, &Event::Hovered(false), now);
        }
        for id in entered {
            self.send(common, id, &Event::Hovered(true), now);
        }
    }

    /// 按了键、按下了指针：告诉指针底下的各层（[`Event::HoverSpent`]）。
    pub(super) fn spend_hover(&mut self, common: &mut Common<A>, now: Instant) {
        for id in self.hovered.clone() {
            self.send(common, id, &Event::HoverSpent, now);
        }
    }

    /// 推动画到 `now`；停下来要定时的（悬停提示该出来）记下来。
    pub(super) fn animate(&mut self, now: Instant) {
        let seconds = self.last_tick.map_or(FIRST_FRAME_SECONDS, |last| {
            now.saturating_duration_since(last).as_secs_f64()
        });
        for (id, delay) in self.tree.animate(seconds) {
            self.timers.retain(|(timer, _)| *timer != id);
            self.timers.push((id, now + delay));
        }
        self.glow.step(seconds);
        self.last_tick = (self.tree.is_animating() || self.glow.is_running()).then_some(now);
    }

    /// 树上的旧内容（换掉了、还没排版）先换下来，再接输入。
    pub(super) fn catch_up(&mut self, common: &mut Common<A>, now: Instant) {
        if self.tree.awaits_swap() {
            self.arrange(common, now);
        }
    }

    /// 排版，再把悬停、焦点、拖着的东西跟到排完的样子上。
    fn arrange(&mut self, common: &mut Common<A>, now: Instant) {
        let constraints = Constraints::tight(self.size.width as f32, self.size.height as f32);
        let shown = self.shown_path();
        self.tree
            .layout_root(constraints, &mut common.shared, &common.app);
        self.release_inert_focus(common, now);
        self.forget_removed();
        for tell in self.tree.take_farewells() {
            tell(&mut common.app);
            common.view_stale = true;
        }
        // 排版时才建出来的控件（换页时的新页、列表滚到的行）要的焦点这就给，不等下一次重新描述。
        self.settle_focus(common, now);
        self.reshow(common, shown, now);
        self.access_stale = true;
        // 内容在不动的指针底下挪了（滚动、展开），悬停跟着换到现在指针下面的那个。
        if let (Some((x, y)), None) = (self.pointer, self.captured) {
            let path = self.hit(x, y);
            if path != self.hovered {
                self.update_hover(common, path, now);
                self.glow.content_moved();
            }
        }
        // 拖进来的东西也一样：停着不动、底下的内容挪了（拖到边上自己滚、停久了打开的文件夹），按停着的地方
        // 重新问谁接，亮的那块跟着换。
        if let Some(drag) = self.dragging_in {
            self.drag_over(common, drag.at, (drag.offered, drag.origin), now);
        }
    }

    /// 排版（要的话），该露出来的滚出来，悬停底跟到排完的样子上。
    fn settle_places(&mut self, common: &mut Common<A>, now: Instant) {
        if self.tree.needs_layout() {
            self.arrange(common, now);
        }
        self.reveal_shown_focus();
        self.reveal_caret();
        self.reveal_asked();
        self.place_glow(common);
    }

    /// 少动画：画之前把动作走完。弹簧推一步就到位，可是换内容、悬停底是这一帧排版时才起步的，等下一帧再推的话，
    /// 这一帧就把起点画了出来，新旧错开叠着闪一下。这一帧推过了，再推时间几乎不往前走：等着的（悬停底离开后停的那一会儿）、
    /// 一直转的圈推了也不变，不会停，所以只推够最多的几段。
    fn land(&mut self, common: &mut Common<A>, now: Instant) {
        for _ in 0..LANDING_STAGES {
            if !self.tree.is_animating() && !self.glow.is_running() {
                return;
            }
            self.animate(now);
            self.settle_places(common, now);
        }
    }

    /// 排版（要的话），再按变化区域画窗口。弹出面由平台另外逐个画。
    pub(super) fn paint(
        &mut self,
        common: &mut Common<A>,
        now: Instant,
        canvas: &mut dyn PaintTarget,
        damage: &mut Damage,
    ) {
        self.settle_places(common, now);
        if tondo::reduced_motion() {
            self.land(common, now);
        }
        // 还没交给平台画过的弹出面：攒着的变化没用，第一次总是整面画。
        let fresh: Vec<NodeId> = self
            .tree
            .popups()
            .iter()
            .map(|popup| popup.float)
            .filter(|float| !self.painted_popups.contains(float))
            .collect();
        for float in fresh {
            self.tree.mark_painted(Surface::Popup(float));
        }
        let tree = &self.tree;
        self.painted_popups
            .retain(|float| tree.popups().iter().any(|popup| popup.float == *float));
        // 画布是新的（换了画法）时也整面画：尺寸、缩放都没变，应用不会知道。
        if self.full_repaint || canvas.fresh() {
            self.full_repaint = false;
            self.painted_popups.clear();
            self.tree.mark_painted(Surface::Window);
            let bounds = canvas.bounds();
            self.tree
                .paint(&mut canvas.painting().region(bounds), &mut common.shared);
            damage.add(bounds);
            #[cfg(test)]
            {
                self.repainted = damage.clone();
            }
            return;
        }
        let repaint = self.tree.take_damage(Surface::Window, canvas);
        if !repaint.changed.is_empty() {
            common.shared.kept_glass = repaint.kept_glass;
            let mut painting = canvas.painting();
            for region in repaint.regions.rects() {
                self.tree
                    .paint(&mut painting.region(*region), &mut common.shared);
            }
            drop(painting);
            common.shared.kept_glass = None;
            damage.extend(&repaint.changed);
        }
        #[cfg(test)]
        {
            self.repainted = repaint.regions;
        }
    }

    /// 这个窗口自己还有要画的（全局的：描述过期、换主题、应用在走时间，由 [`super::Runtime`] 另看）。
    pub(super) fn wants_frame(&self) -> bool {
        self.full_repaint
            || self.tree.needs_layout()
            || self.tree.has_damage()
            || self.tree.is_animating()
            || self.glow.is_running()
            || self.reveal_pending
            || self.caret_to_reveal.is_some()
            || self.tree.has_reveal_requests()
    }

    pub(super) fn text_cursor(&self) -> Option<Rect> {
        let id = self.focused?;
        self.tree.widget(id).text_cursor(self.tree.bounds(id))
    }

    /// 按住的控件先说了算：抓着图片平移时指针划到别的控件上还是抓着的样子。能点的是手形还是箭头照主题。
    pub(super) fn pointer_shape(&self, theme: &Theme) -> PointerShape {
        let shape = self
            .captured
            .iter()
            .chain(self.hovered.iter().rev())
            .map(|id| self.tree.widget(*id).pointer_shape())
            .find(|shape| *shape != PointerShape::Default);
        match shape {
            Some(PointerShape::Pointer) => theme.clickable_pointer,
            Some(shape) => shape,
            None => PointerShape::Default,
        }
    }

    /// 给读屏软件的整棵树。菜单开着时按键归最里层的菜单（见 [`Pane::input`]），读屏软件的焦点也在那。
    pub(super) fn readable(&self) -> accesskit::TreeUpdate {
        let focus = self.tree.open_menu().or(self.focused);
        self.tree.accessibility(&self.title, focus)
    }

    /// 读屏软件要做的事：「按一下」交给那个控件，它不接就往上交（上面的知道是它第几个子控件那一支）；
    /// 「聚焦」给能拿焦点的。读屏软件手里的编号可能是已经删掉的节点，认不出就不做。
    pub(super) fn accessibility_action(
        &mut self,
        common: &mut Common<A>,
        request: &accesskit::ActionRequest,
        now: Instant,
    ) {
        let (target, part) = access_target(request.target_node);
        if !self.listed || !self.tree.contains(target) {
            return;
        }
        match request.action {
            accesskit::Action::Click => {
                let path = self.tree.path_to(target);
                let mut pressed = part.map_or(Pressed::Itself, Pressed::Part);
                for depth in (0..path.len()).rev() {
                    let id = path[depth];
                    if self.send(common, id, &Event::Activate(pressed), now) == Status::Handled {
                        break;
                    }
                    let Some(parent) = depth.checked_sub(1) else {
                        break;
                    };
                    let index = self
                        .tree
                        .children(path[parent])
                        .iter()
                        .position(|sibling| *sibling == id);
                    pressed = Pressed::Child(index.expect("路径上的节点是上一个的子节点"));
                }
            }
            accesskit::Action::Focus if self.tree.widget(target).focusable() => {
                self.set_focus(common, Some(target), now);
            }
            _ => {}
        }
    }

    pub(super) fn next_wakeup(&self) -> Option<Instant> {
        self.timers.iter().map(|(_, at)| *at).min()
    }
}
