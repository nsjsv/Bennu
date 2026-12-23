//! 列表里能展开的一行行（文件夹在原地展开）：应用把展开了的树压平成一串给列表，每行说第几层、
//! 能不能展开、展没展开；列表在内容前面按层让出缩进，能展开的画个小箭头，点箭头、按左右键报给应用，
//! 应用展开或收起后给新的一串。子项用到才读、读完再给，都是应用的事。

use std::rc::Rc;

use tondo::{Key, Painter, PointerButton, PointerShape, Spring, SpringParams};

use super::List;
use crate::element::Element;
use crate::selection::Selection;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};
use crate::widgets::jelly::BOUNCE;
use crate::widgets::morph::emerging;
use crate::widgets::press::hand;

/// 每深一层缩进多少、小箭头占多宽、箭头画多大（逻辑像素）。
const INDENT: f32 = 18.0;
const TOGGLE: f32 = 18.0;
const CHEVRON: f32 = 14.0;

pub(super) type ShapeFn<S> = Rc<dyn Fn(&S, usize) -> Branch>;
pub(super) type ToggleAction<S> = Rc<dyn Fn(&mut S, usize)>;

/// 树里一行：第几层（最外面是 0），能不能展开、展没展开。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Branch {
    pub depth: usize,
    pub fold: Fold,
}

/// 一行能不能展开、展没展开。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    /// 文件、空文件夹：没有箭头。
    Leaf,
    Closed,
    Open,
}

pub(super) struct Outline<S: 'static> {
    pub(super) shape: ShapeFn<S>,
    pub(super) on_toggle: ToggleAction<S>,
}

impl<S: 'static> Outline<S> {
    /// 第 `index` 行的内容前面加上缩进和箭头。
    pub(super) fn twig(&self, app: &S, index: usize, content: Element<S>) -> Element<S> {
        Element::new(Twig {
            index,
            branch: (self.shape)(app, index),
            content: Some(content),
            on_toggle: self.on_toggle.clone(),
        })
    }
}

impl<S: 'static> List<S> {
    /// 树里的左右键：→ 展开收着的，已经展开的走到第一个子项；← 收起展开着的，别的走到上一层。
    /// 不是树、没有焦点、按着修饰键的不管。
    pub(super) fn fold_key(&self, key: Key, cx: &mut EventCx<'_, S>) -> Status {
        let (Some(outline), Some(at)) = (&self.outline, self.selection.cursor()) else {
            return Status::Ignored;
        };
        let shape = outline.shape.clone();
        let branch = shape(cx.app(), at);
        let target = match (key, branch.fold) {
            (Key::Right, Fold::Closed) | (Key::Left, Fold::Open) => {
                let toggle = outline.on_toggle.clone();
                cx.update(|app| toggle(app, at));
                return Status::Handled;
            }
            (Key::Right, Fold::Open) => (at + 1 < self.count
                && shape(cx.app(), at + 1).depth > branch.depth
                && !self.is_inert(at + 1))
            .then_some(at + 1),
            // 往上找第一个浅一层的：压平的树里父项总在子项上面。
            (Key::Left, _) => (0..at)
                .rev()
                .find(|&index| shape(cx.app(), index).depth < branch.depth),
            _ => None,
        };
        if let Some(target) = target {
            self.select(cx, Selection::only(target));
        }
        Status::Handled
    }
}

/// 一行的内容前面让出缩进和箭头的位置。
struct Twig<S: 'static> {
    index: usize,
    branch: Branch,
    /// 新描述带来的内容，交给树以后就空了。
    content: Option<Element<S>>,
    on_toggle: ToggleAction<S>,
}

impl<S: 'static> Widget<S> for Twig<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Twig<S> = newer(newer_widget);
        let change = Change::layout_if(&self.branch.depth, &incoming.branch.depth);
        *self = incoming;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        let open = self.branch.fold == Fold::Open;
        let chevron = match self.branch.fold {
            Fold::Leaf => None,
            Fold::Closed | Fold::Open => Some(Chevron {
                index: self.index,
                open,
                on_toggle: self.on_toggle.clone(),
                turn: Spring::new(f64::from(u8::from(open)), BOUNCE),
                hover: Spring::new(0.0, SpringParams::FADE),
                painted: (if open { 150 } else { 50 }, 0),
            }),
        };
        // 网格里没有箭头：换成列表时淡入。
        let chevron = chevron.map(|chevron| emerging(chevron).into());
        Children::New([content].into_iter().chain(chevron).collect())
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let indent = cx.px(INDENT * self.branch.depth as f32).round();
        let toggle = cx.px(TOGGLE).round();
        let lead = indent + toggle;
        let children = cx.children();
        let room = Constraints {
            min: Extent::new(
                (constraints.min.width - lead).max(0.0),
                constraints.min.height,
            ),
            max: Extent::new(
                (constraints.max.width - lead).max(0.0),
                constraints.max.height,
            ),
        };
        let content = cx.measure(children[0], room);
        let height = content.height.max(constraints.min.height);
        cx.place(
            children[0],
            lead,
            ((height - content.height) / 2.0).max(0.0).round(),
        );
        if let Some(chevron) = children.get(1) {
            cx.measure(*chevron, Constraints::tight(toggle, toggle));
            cx.place(*chevron, indent, ((height - toggle) / 2.0).round());
        }
        Extent::new(
            (lead + content.width).clamp(constraints.min.width, constraints.max.width),
            height,
        )
    }
}

crate::into_element!(generic Twig);

/// 能展开的那行前面的小箭头：收着朝右，展开时转下去（带一点回弹）。按下就报，和点文件夹前面的
/// 箭头一样跟手；按在箭头上不选中这一行。
struct Chevron<S: 'static> {
    index: usize,
    open: bool,
    on_toggle: ToggleAction<S>,
    /// 转了多少：0 朝右，1 朝下。
    turn: Spring,
    hover: Spring,
    /// 画出来的转角（转了多少 × 100 + 50，回弹时冲过头也装得下）和悬停深浅。
    painted: (u8, u8),
}

impl<S: 'static> Widget<S> for Chevron<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Chevron<S> = newer(newer_widget);
        let mut change = Change::NONE;
        if incoming.open != self.open {
            self.turn.set_target(f64::from(u8::from(incoming.open)));
            change = Change::ANIMATE;
        }
        self.index = incoming.index;
        self.open = incoming.open;
        self.on_toggle = incoming.on_toggle;
        change
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.max
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let bounds = cx.bounds;
        let center = (
            bounds.x as f32 + bounds.width as f32 / 2.0,
            bounds.y as f32 + bounds.height as f32 / 2.0,
        );
        // 24 格上朝右的箭头，绕中心转。
        let unit = cx.px(CHEVRON) / 24.0;
        let angle = ((f32::from(self.painted.0) - 50.0) / 100.0 * 90.0).to_radians();
        let (sin, cos) = angle.sin_cos();
        let points: Vec<(f32, f32)> = [(9.5, 6.0), (15.5, 12.0), (9.5, 18.0)]
            .iter()
            .map(|&(x, y): &(f32, f32)| {
                let (x, y) = ((x - 12.0) * unit, (y - 12.0) * unit);
                (center.0 + x * cos - y * sin, center.1 + x * sin + y * cos)
            })
            .collect();
        let color = palette
            .muted
            .mix(palette.text, f32::from(self.painted.1) / 255.0);
        painter.draw_polyline(&points, 1.85 * unit, color);
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::Hovered(inside) => {
                self.hover.set_target(f64::from(u8::from(inside)));
                Status::Ignored
            }
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            } => {
                let (toggle, index) = (self.on_toggle.clone(), self.index);
                cx.update(|app| toggle(app, index));
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(true)
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.turn.step(seconds);
        self.hover.step(seconds);
        let look = (
            (self.turn.value().clamp(-0.5, 1.5) * 100.0 + 50.0).round() as u8,
            (self.hover.value().clamp(0.0, 1.0) * 255.0).round() as u8,
        );
        let change = Change::paint_if(&self.painted, &look);
        self.painted = look;
        Animation {
            change,
            running: !self.turn.is_settled() || !self.hover.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Chevron);
