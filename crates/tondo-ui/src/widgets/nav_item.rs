//! 侧栏里的一项：图标（或颜色点、转圈）加名字，右边可以有一个控件。选中时换强调色，底色是导航垫在底下的选中块、
//! 窗口那一块悬停底。

use std::rc::Rc;

use tondo::accesskit::{Action, Node, Role};
use tondo::{
    DragOrigin, FontWeight, Painter, PointerButton, PointerShape, Rect, Spring, SpringParams,
    TextLine, TransferKinds,
};

use super::super::dots::dots;
use super::super::icon::draw_icon;
use super::super::list::glow::paint_drop_target;
use super::super::press::{hand, quantize};
use super::super::ring::progress_ring;
use super::{
    ChooseAction, InsertTakes, ItemDropAction, ItemTakes, NavMark, Presence, ICON, ICON_GAP,
    INSERT_EDGE, INSET, LEVEL_INDENT,
};
use crate::element::Element;
use crate::glow::{Parking, Spot};
use crate::theme::Theme;
use crate::units::{Constraints, Extent};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Pressed,
    Status, Widget,
};

pub(super) struct NavItem<S: 'static> {
    pub(super) label: String,
    pub(super) mark: NavMark,
    /// 代替 `mark` 的一样；交给树以后就空了，画没画着看 `pictured`。
    pub(super) picture: Option<Element<S>>,
    pub(super) pictured: bool,
    pub(super) depth: usize,
    pub(super) presence: Presence,
    pub(super) selected: bool,
    pub(super) picked: bool,
    /// 名字右边的控件；交给树以后就空了。
    pub(super) trailing: Option<Element<S>>,
    /// 方向键选到了这一项：接过焦点。
    pub(super) takes_focus: bool,
    pub(super) choose: Option<ChooseAction<S>>,
    /// 按下交给导航：能拖着换位置的，松手才算选了它。
    pub(super) draggable: bool,
    pub(super) drop: Option<ItemDrop<S>>,
    /// 在能插的那组里：拖着这个说要的东西时，上下边是缝（交给导航插一项），不是放进这一项。
    pub(super) edges: Option<InsertTakes<S>>,
    pub(super) state: ItemState,
}

/// 新描述不带来的：拖着文件停在这一项上、放得进去的样子淡入淡出和画出来的浓淡（按 4096 取整），排好的名字，
/// 右边的控件多宽（物理像素，没有是 0）。
pub(super) struct ItemState {
    dropping: Spring,
    drop_shown: i32,
    shaped: Option<(f32, TextLine)>,
    trailing_width: f32,
}

impl Default for ItemState {
    fn default() -> Self {
        Self {
            dropping: Spring::new(0.0, SpringParams::FADE),
            drop_shown: 0,
            shaped: None,
            trailing_width: 0.0,
        }
    }
}

/// 这一项接不接放进来的文件、放下了做什么。
pub(super) struct ItemDrop<S> {
    pub(super) takes: ItemTakes<S>,
    pub(super) on_drop: ItemDropAction<S>,
}

impl<S: 'static> NavItem<S> {
    /// 拖着的东西停在 `y`（窗口坐标）时放得进来的哪几种：这一项不接的、停在交给导航插一项的缝里的都没有。
    fn takes(&self, cx: &EventCx<'_, S>, y: f64, origin: DragOrigin) -> TransferKinds {
        match &self.drop {
            Some(drop) if !self.on_edge(cx, y, origin) => (drop.takes)(cx.app(), origin),
            Some(_) | None => TransferKinds::NONE,
        }
    }

    /// 拖着的停在 `y`（窗口坐标）是在上下边的缝里，交给导航插一项。
    fn on_edge(&self, cx: &EventCx<'_, S>, y: f64, origin: DragOrigin) -> bool {
        let bounds = cx.bounds();
        let edge = f64::from(INSERT_EDGE * cx.scale());
        let in_band = y < f64::from(bounds.y) + edge || y >= f64::from(bounds.bottom()) - edge;
        in_band
            && self
                .edges
                .as_ref()
                .is_some_and(|takes| takes(cx.app(), origin))
    }

    /// 放得进的样子淡入（`true`）、淡出。
    fn light(&mut self, lit: bool, cx: &mut EventCx<'_, S>) {
        self.state.dropping.set_target(f64::from(u8::from(lit)));
        cx.invalidate(Change::ANIMATE);
    }

    /// 图标那一格的左边离自己左边多远（逻辑像素）。
    fn mark_left(&self) -> f32 {
        INSET + self.depth as f32 * LEVEL_INDENT
    }
}

impl<S: 'static> Widget<S> for NavItem<S> {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::ListBoxOption);
        node.set_label(self.label.as_str());
        node.set_selected(self.selected || self.picked);
        if self.presence == Presence::Busy {
            node.set_busy();
        }
        if self.choose.is_some() {
            node.add_action(Action::Click);
        }
        Some(node)
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: NavItem<S> = newer(newer_widget);
        let looks = |item: &Self| (item.presence, item.selected, item.picked, item.pictured);
        let mut change = Change::paint_if(
            &(&self.mark, looks(self)),
            &(&incoming.mark, looks(&incoming)),
        ) | Change::layout_if(&self.depth, &incoming.depth);
        let mut state = std::mem::take(&mut self.state);
        if self.label != incoming.label {
            state.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        if incoming.takes_focus {
            change |= Change::FOCUS;
        }
        *self = NavItem { state, ..incoming };
        change
    }

    /// 颜色点、代替图标的、转圈，和右边的控件。
    fn children(&mut self, _app: &S) -> Children<S> {
        let mark = match (self.picture.take(), &self.mark, self.presence) {
            (_, _, Presence::Busy) => Some(progress_ring(None).size(ICON).into()),
            (Some(picture), _, _) => Some(picture),
            (None, NavMark::Dots(colors), _) => Some(dots(colors.clone()).into()),
            (None, NavMark::Icon(_), _) => None,
        };
        // 哪个是哪个按 key 认：图标换成转圈时右边的控件还是原来那个。
        let mark = mark.map(|mark: Element<S>| mark.key("mark"));
        let trailing = self.trailing.take().map(|control| control.key("trailing"));
        Children::New(mark.into_iter().chain(trailing).collect())
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.choose.is_some())
    }

    /// Tab 只停在选中的那一项上：一组只占一个位置，项和项之间用上下键走。
    fn focusable(&self) -> bool {
        self.selected && self.choose.is_some()
    }

    /// 能选的项悬停时垫满整项。
    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.choose
            .as_ref()
            .map(|_| Spot::filling(bounds, theme.radius.control, scale))
    }

    fn glow_parking(&self) -> Parking {
        match self.selected {
            true => Parking::Chosen,
            false => Parking::Sidebar,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.body);
        if self.state.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            let line = cx.text().line(&self.label, size, FontWeight::Medium);
            self.state.shaped = Some((size, line));
        }
        let own = constraints.min;
        let mut children = cx.children().into_iter();
        let marked = matches!(self.mark, NavMark::Dots(_))
            || self.pictured
            || self.presence == Presence::Busy;
        if marked {
            let mark = children.next().expect("颜色点、代替图标的、转圈是头一个");
            let extent = cx.measure(mark, Constraints::new(own.width, own.height));
            let left = cx.px(self.mark_left()) + (cx.px(ICON) - extent.width) / 2.0;
            cx.place(
                mark,
                left.round(),
                ((own.height - extent.height) / 2.0).round(),
            );
        }
        if let Some(control) = children.next() {
            let extent = cx.measure(control, Constraints::new(own.width, own.height));
            cx.place(
                control,
                (own.width - extent.width - cx.px(INSET / 2.0)).round(),
                ((own.height - extent.height) / 2.0).round(),
            );
            self.state.trailing_width = extent.width;
        } else {
            self.state.trailing_width = 0.0;
        }
        own
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let state = &mut self.state;
        state.dropping.step(seconds);
        let shown = quantize(state.dropping.value());
        let change = Change::paint_if(&state.drop_shown, &shown);
        state.drop_shown = shown;
        Animation {
            change,
            running: !state.dropping.is_settled(),
            ..Animation::IDLE
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let radius = cx.px(cx.theme.radius.control);
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        // 选中的那一项的底是导航的选中块，会滑过来；这里只管另外几个。
        if self.picked && !self.selected {
            painter.fill_rounded_rect(bounds, radius, palette.accent_soft);
        }
        if self.state.drop_shown > 0 {
            let alpha = self.state.dropping.value() as f32;
            paint_drop_target(painter, cx, bounds, radius, alpha);
        }
        let palette = &cx.theme.palette;
        let lit = self.selected || self.picked;
        let here = self.presence == Presence::Here;
        let icon = cx.px(ICON).round() as i32;
        let frame = Rect::new(
            bounds.x + cx.px(self.mark_left()).round() as i32,
            bounds.y + (bounds.height - icon) / 2,
            icon,
            icon,
        );
        if let (NavMark::Icon(mark), false, Presence::Here | Presence::Away) =
            (&self.mark, self.pictured, self.presence)
        {
            let color = match (lit, here) {
                (true, _) => palette.accent_ink,
                (false, true) => palette.muted,
                (false, false) => palette.faint,
            };
            draw_icon(painter, mark, frame, color);
        }
        if let Some((_, line)) = &self.state.shaped {
            let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
            let x = frame.right() + cx.px(ICON_GAP).round() as i32;
            // 放不下时末尾省略，不让字被项的边、右边的控件切掉半个。
            let right = match self.state.trailing_width {
                0.0 => cx.px(INSET),
                width => width + cx.px(INSET / 2.0),
            };
            let color = match (lit, here) {
                (true, _) => palette.on_accent_soft,
                (false, true) => palette.text,
                (false, false) => palette.muted,
            };
            line.draw_fitted(
                painter,
                cx.text,
                x,
                y,
                bounds.right() - right.round() as i32 - x,
                color,
            );
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            } if self.draggable => Status::Ignored,
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            }
            | Event::Activate(Pressed::Itself) => {
                if let (Some(choose), false) = (self.choose.clone(), self.selected) {
                    cx.update(|app| choose(app));
                }
                Status::Handled
            }
            Event::DragOver {
                y, offered, origin, ..
            } if self.takes(cx, y, origin).any_of(offered) => {
                cx.accept_drop(self.takes(cx, y, origin));
                self.light(true, cx);
                Status::Handled
            }
            Event::DragLeft => {
                self.light(false, cx);
                Status::Ignored
            }
            Event::Drop {
                y,
                ref transfer,
                origin,
                ..
            } if self.takes(cx, y, origin) != TransferKinds::NONE => {
                self.light(false, cx);
                let on_drop = Rc::clone(&self.drop.as_ref().expect("放得进才接").on_drop);
                let dropped = transfer.clone();
                cx.update(move |app| on_drop(app, dropped, origin));
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}
