//! 列表里能展开的一行行（文件夹在原地展开）：应用把展开了的树压平成一串给列表，每行说第几层、
//! 能不能展开、展没展开；列表在内容前面按层让出缩进，能展开的画个小箭头，点箭头、按左右键报给应用，
//! 应用展开或收起后给新的一串。子项用到才读、读完再给，都是应用的事。

use std::rc::Rc;

use tondo::{Key, Painter, PointerButton, PointerShape, Spring, SpringParams};

use super::List;
use crate::element::Element;
use crate::selection::Selection;
use crate::units::{Align, Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};
use crate::widgets::arrow::draw_arrow;
use crate::widgets::jelly::BOUNCE;
use crate::widgets::morph::{emerging, tagged};
use crate::widgets::press::hand;

/// 每深一层缩进多少、小箭头占多宽、箭头画多大（逻辑像素）。
const INDENT: f32 = 18.0;
const TOGGLE: f32 = 18.0;
const CHEVRON: f32 = 14.0;

pub(super) type ShapeFn<S> = Rc<dyn Fn(&S, usize) -> Branch>;
pub(super) type ToggleAction<S> = Rc<dyn Fn(&mut S, usize)>;
type ArrowTag<S> = Rc<dyn Fn(&S, usize) -> u64>;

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
    /// 各行的箭头叫什么（[`List::arrows_fly_as`]）。
    pub(super) arrow_tag: Option<ArrowTag<S>>,
    pub(super) on_toggle: ToggleAction<S>,
}

/// 网格里小箭头那个圆钮多大（逻辑像素）。
const BUTTON: f32 = 22.0;

/// 圆钮的中心在哪（逻辑像素）：从格子内容的左边、正中、右边（`from`）往右 `right`，离上边 `down`。
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Corner {
    from: Align,
    right: f32,
    down: f32,
}

impl<S: 'static> List<S> {
    /// 网格里小箭头放在哪：圆钮的中心从格子内容的左边、正中、右边（`from`）往右 `right`、离上边 `down`（逻辑像素）。
    /// 指针在这一格上、选中了、展开着时才有。
    pub fn unfold_corner(mut self, from: Align, right: f32, down: f32) -> Self {
        self.unfold_corner = Some(Corner { from, right, down });
        self
    }
}

impl<S: 'static> List<S> {
    /// 各行的箭头（有箭头的才问）认它用 `tag`（[`crate::morph_tag`]）：换看法、放大缩小时跟着那一行从原来的地方过来。
    pub fn arrows_fly_as(mut self, tag: impl Fn(&S, usize) -> u64 + 'static) -> Self {
        let outline = self.outline.as_mut().expect("先有能展开的行");
        outline.arrow_tag = Some(Rc::new(tag));
        self
    }
}

impl<S: 'static> Outline<S> {
    /// 网格里第 `index` 个条目的内容，能展开的右下角叠一个箭头（`corner` 见 [`List::unfold_corner`]）。
    pub(super) fn corner(
        &self,
        app: &S,
        index: usize,
        content: Element<S>,
        corner: Corner,
        selected: bool,
    ) -> Element<S> {
        let open = match (self.shape)(app, index).fold {
            Fold::Leaf => return content,
            Fold::Closed => false,
            Fold::Open => true,
        };
        Element::new(Cornered {
            corner,
            content: Some(content),
            chevron: Some(Chevron::new(index, open, true, self.on_toggle.clone())),
            always: open || selected,
            shown: Spring::new(f64::from(u8::from(open || selected)), SpringParams::FADE),
            hovered: false,
        })
    }

    /// 第 `index` 行的内容前面加上缩进和箭头。
    pub(super) fn twig(&self, app: &S, index: usize, content: Element<S>) -> Element<S> {
        let branch = (self.shape)(app, index);
        let tag = self
            .arrow_tag
            .as_ref()
            .filter(|_| branch.fold != Fold::Leaf);
        Element::new(Twig {
            index,
            arrow_tag: tag.map(|tag| tag(app, index)),
            branch,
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
    arrow_tag: Option<u64>,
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
            Fold::Closed | Fold::Open => Some(Chevron::new(
                self.index,
                open,
                false,
                self.on_toggle.clone(),
            )),
        };
        // 网格里没有箭头：换成列表时淡入。
        let chevron = chevron.map(|chevron| match self.arrow_tag {
            Some(tag) => tagged(tag, chevron).into(),
            None => emerging(chevron).into(),
        });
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
            // 和行一样高，箭头画在正中：行变高变矮时它跟着一起走。
            cx.measure(*chevron, Constraints::tight(toggle, height));
            cx.place(*chevron, indent, 0.0);
        }
        Extent::new(
            (lead + content.width).clamp(constraints.min.width, constraints.max.width),
            height,
        )
    }
}

crate::into_element!(generic Twig);

/// 网格里能展开的一格：小箭头叠在图标的右下角（[`List::unfold_corner`]），指针来了淡入，走了淡出。
struct Cornered<S: 'static> {
    corner: Corner,
    /// 新描述带来的内容、箭头，交给树以后就空了。
    content: Option<Element<S>>,
    chevron: Option<Chevron<S>>,
    /// 展开着、选中了：指针不在也有。
    always: bool,
    hovered: bool,
    shown: Spring,
}

impl<S: 'static> Cornered<S> {
    fn aim(&mut self) {
        let wanted = self.always || self.hovered;
        self.shown.set_target(f64::from(u8::from(wanted)));
    }
}

impl<S: 'static> Widget<S> for Cornered<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Cornered<S> = newer(newer_widget);
        let mut change = Change::layout_if(&self.corner, &incoming.corner);
        if self.always != incoming.always {
            change |= Change::ANIMATE;
        }
        self.corner = incoming.corner;
        self.content = incoming.content;
        self.chevron = incoming.chevron;
        self.always = incoming.always;
        self.aim();
        change
    }

    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        let chevron = self.chevron.take().expect("每份新描述都带着箭头");
        // 列表里箭头在名字前面：换成网格时淡入。
        Children::New(vec![content, emerging(chevron).into()])
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let children = cx.children();
        let size = cx.measure(children[0], constraints);
        cx.place(children[0], 0.0, 0.0);
        let button = cx.px(BUTTON).round();
        let Corner { from, right, down } = self.corner;
        let start = match from {
            Align::Start => 0.0,
            Align::Center => size.width / 2.0,
            Align::End => size.width,
        };
        cx.measure(children[1], Constraints::tight(button, button));
        cx.place(
            children[1],
            (start + cx.px(right) - button / 2.0).round(),
            (cx.px(down) - button / 2.0).round(),
        );
        cx.fade(children[1], self.shown.value().clamp(0.0, 1.0) as f32);
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if let Event::Hovered(inside) = *event {
            self.hovered = inside;
            self.aim();
            cx.invalidate(Change::ANIMATE);
        }
        Status::Ignored
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.shown.step(seconds);
        Animation {
            change: Change::LAYOUT,
            running: !self.shown.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Cornered);

/// 能展开的小箭头：收着朝右，展开时转下去（带一点回弹）；网格里展开的内容在下面，收着朝下，展开时转上去，画在一个圆钮
/// 上（底下可能是图片）。按下就报，和点文件夹前面的箭头一样跟手；按在箭头上不选中这一项。
pub(crate) struct Chevron<S: 'static> {
    index: usize,
    open: bool,
    round: bool,
    on_toggle: ToggleAction<S>,
    /// 转了多少：0 朝右，1 朝下。
    turn: Spring,
    hover: Spring,
    /// 画出来的转角（转了多少 × 100 + 50，回弹时冲过头也装得下）和悬停深浅。
    painted: (u8, u8),
}

impl<S: 'static> Chevron<S> {
    fn new(index: usize, open: bool, round: bool, on_toggle: ToggleAction<S>) -> Self {
        Self {
            index,
            open,
            round,
            on_toggle,
            turn: Spring::new(f64::from(u8::from(open)), BOUNCE),
            hover: Spring::new(0.0, SpringParams::FADE),
            painted: (if open { 150 } else { 50 }, 0),
        }
    }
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
        let turned = (f32::from(self.painted.0) - 50.0) / 100.0;
        let angle = match self.round {
            true => 90.0 - 180.0 * turned,
            false => 90.0 * turned,
        };
        let hover = f32::from(self.painted.1) / 255.0;
        let color = palette.muted.mix(palette.text, hover);
        if self.round {
            let radius = bounds.width as f32 / 2.0;
            painter.fill_circle(center, radius, palette.outline);
            let face = palette.popover.mix(palette.text, 0.08 * hover);
            painter.fill_circle(center, radius - cx.px(1.0), face);
        }
        draw_arrow(painter, center, cx.px(CHEVRON), angle, color);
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
