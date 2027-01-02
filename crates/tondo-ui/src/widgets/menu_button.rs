//! 点了弹出一块菜单的按钮（搜索的筛选条：范围、类型、时间）：菜单贴在按钮下面，至少和按钮一样宽。按钮长什么样
//! 由应用给（图标加字）；悬停底是窗口的那一块。几项里选一项的（[`choice_button`]：编码、倍速）打开时高亮选着的那项，
//! 项多时在里面滚。

use std::rc::Rc;

use tondo::accesskit::{Action, HasPopup, Node, Role};
use tondo::{Key, Painter, PointerButton, PointerShape, PopupSide, Rect, Spring};

use super::arrow::draw_arrow;
use super::content::Content;
use super::layout::{container, space};
use super::menu::{menu_panel, options_panel};
use super::menu_item::MenuItem;
use super::press::{hand, quantize, GLIDE};
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::{Theme, Tone};
use crate::units::{Constraints, Edges, Extent, Frame};
use crate::widget::{
    newer, AccessCx, Anchor, Animation, Change, Children, Event, EventCx, LayoutCx, Leaving,
    PaintCx, Pressed, Status, Widget,
};

type Items<S> = Rc<dyn Fn(&S) -> Vec<MenuItem<S>>>;
type OpenAction<S> = Rc<dyn Fn(&mut S)>;

pub struct MenuButton<S: 'static> {
    content: Content<S>,
    items: Items<S>,
    on_open: Option<OpenAction<S>>,
    kind: Kind,
    open: Option<Opened>,
    /// 第几次打开：每次是新的一块菜单（重新淡入）。
    opened: u32,
    /// 自己画的箭头（[`arrow_choices`]）。
    arrow: Option<Arrow>,
}

struct Arrow {
    /// 边长（逻辑像素）。
    side: f32,
    /// 转了多少：0 朝右，1 朝下。
    turn: Spring,
    painted: i32,
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Menu,
    Choices,
}

/// 菜单开着，怎么开的：指针按开的记着在哪按的（选项的高光从那里出来）。
#[derive(Clone, Copy, Debug)]
enum Opened {
    At(f64, f64),
    ByKeys,
}

/// 点 `content` 弹出 `items` 给的选项，选着的那项打勾（[`MenuItem::checked`]）；`items` 打开时才调。
pub fn choice_button<S: 'static>(
    content: impl Into<Element<S>>,
    items: impl Fn(&S) -> Vec<MenuItem<S>> + 'static,
) -> MenuButton<S> {
    MenuButton {
        kind: Kind::Choices,
        ..menu_button(content, items)
    }
}

/// 一个边长 `side`、四周空出 `padding`（逻辑像素）的箭头，点它弹出 `items` 给的选项，选着的那项打勾。平时朝右，开着时转下来。
pub fn arrow_choices<S: 'static>(
    side: f32,
    padding: Edges,
    items: impl Fn(&S) -> Vec<MenuItem<S>> + 'static,
) -> MenuButton<S> {
    let arrow = Arrow {
        side,
        turn: Spring::new(0.0, GLIDE),
        painted: 0,
    };
    MenuButton {
        arrow: Some(arrow),
        ..choice_button(container(space(side, side)).padding(padding), items)
    }
}

/// 点 `content` 弹出 `items` 给的菜单；`items` 打开时才调。
pub fn menu_button<S: 'static>(
    content: impl Into<Element<S>>,
    items: impl Fn(&S) -> Vec<MenuItem<S>> + 'static,
) -> MenuButton<S> {
    MenuButton {
        content: Content::new(content),
        items: Rc::new(items),
        on_open: None,
        kind: Kind::Menu,
        open: None,
        opened: 0,
        arrow: None,
    }
}

impl<S: 'static> MenuButton<S> {
    /// 菜单正要打开：里面列的要现读的，这时去读，读到了 `items` 再给出来。
    pub fn on_open(mut self, action: impl Fn(&mut S) + 'static) -> Self {
        self.on_open = Some(Rc::new(action));
        self
    }

    fn panel(&self, app: &S) -> Option<Element<S>> {
        let anchor = Anchor {
            area: None,
            side: PopupSide::Below,
        };
        let opened = self.open?;
        let items = (self.items)(app);
        let panel = match (self.kind, opened) {
            (Kind::Menu, opened) => menu_panel(items, anchor, matches!(opened, Opened::ByKeys)),
            (Kind::Choices, Opened::At(x, y)) => options_panel(items, anchor, Some((x, y))),
            (Kind::Choices, Opened::ByKeys) => options_panel(items, anchor, None),
        };
        Some(panel.key(self.opened))
    }

    /// 按了它：没开着就打开，开着就收起。
    fn toggle(&mut self, opened: Opened, cx: &mut EventCx<'_, S>) {
        match self.open {
            Some(_) => self.close(cx),
            None => self.open(opened, cx),
        }
    }

    fn close(&mut self, cx: &mut EventCx<'_, S>) {
        self.open = None;
        self.turn_arrow(0.0);
        cx.invalidate(Change::LAYOUT | Change::ANIMATE);
    }

    fn turn_arrow(&mut self, turned: f64) {
        if let Some(arrow) = &mut self.arrow {
            arrow.turn.set_target(turned);
        }
    }

    fn open(&mut self, opened: Opened, cx: &mut EventCx<'_, S>) {
        if let Some(action) = self.on_open.clone() {
            cx.update(|app| action(app));
        }
        self.opened += 1;
        self.open = Some(opened);
        self.turn_arrow(1.0);
        cx.invalidate(Change::LAYOUT | Change::ANIMATE);
    }
}

impl<S: 'static> Widget<S> for MenuButton<S> {
    /// 名字是里面的字；只有图标的，外面包着的悬停提示给（[`Widget::accessible_name`]）。
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::Button);
        node.set_has_popup(HasPopup::Menu);
        node.set_expanded(self.open.is_some());
        node.add_action(Action::Click);
        Some(node)
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: MenuButton<S> = newer(newer_widget);
        self.content = incoming.content;
        self.items = incoming.items;
        self.on_open = incoming.on_open;
        self.kind = incoming.kind;
        Change::NONE
    }

    fn children(&mut self, app: &S) -> Children<S> {
        Children::New(
            [Some(self.content.take()), self.panel(app)]
                .into_iter()
                .flatten()
                .collect(),
        )
    }

    fn leave(&mut self) -> Leaving<S> {
        match self.open.take() {
            Some(_) => Leaving::closing_menu(None),
            None => Leaving::nothing(),
        }
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        let panel = self.panel(cx.app());
        cx.set_float(panel);
        size
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if let Some(arrow) = &self.arrow {
            let bounds = cx.bounds;
            let center = (
                bounds.x as f32 + bounds.width as f32 / 2.0,
                bounds.y as f32 + bounds.height as f32 / 2.0,
            );
            let color = cx.theme.palette.tone(Tone::Faint);
            let degrees = 90.0 * arrow.painted as f32 / 4096.0;
            draw_arrow(painter, center, cx.px(arrow.side), degrees, color);
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let Some(arrow) = &mut self.arrow else {
            return Animation::IDLE;
        };
        arrow.turn.step(seconds);
        let turned = quantize(arrow.turn.value());
        let change = Change::paint_if(&arrow.painted, &turned);
        arrow.painted = turned;
        Animation {
            change,
            running: !arrow.turn.is_settled(),
            ..Animation::IDLE
        }
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        Some(Spot::filling(bounds, theme.radius.control, scale))
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(true)
    }

    fn focusable(&self) -> bool {
        true
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match event {
            &Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                self.toggle(Opened::At(x, y), cx);
                Status::Handled
            }
            Event::Activate(Pressed::Itself) => {
                self.toggle(Opened::ByKeys, cx);
                Status::Handled
            }
            Event::Key(input)
                if self.open.is_none()
                    && (matches!(input.key, Key::Enter | Key::Down)
                        || input.text.as_deref() == Some(" ")) =>
            {
                self.open(Opened::ByKeys, cx);
                Status::Handled
            }
            Event::Dismiss => {
                self.close(cx);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }
}

crate::into_element!(generic MenuButton);
