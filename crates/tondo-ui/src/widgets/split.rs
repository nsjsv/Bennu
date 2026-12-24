//! 分成两块、中间一条能拖的缝（侧栏和内容、内容和右边的面板栏、上面和下面的终端）。一块多大由应用管（默认
//! 前一块，右边的面板栏是后一块），另一块拿剩下的：拖的时候每动一下报一次，应用存下来、下次描述带回来；两边
//! 各有最小的大小，应用管的那块还能有最大的。
//!
//! 哪一块不要了（收起侧栏、关掉终端、关掉一个窗格）就不给：它从边上滑出去，另一块跟着占满；又要了再滑回来（[`Sides`]）。

use std::rc::Rc;

use tondo::{Painter, PointerButton, PointerShape, Rect, Spring, SpringParams};

use sides::Sides;

use super::panel::Panel;
use super::sliding::{sliding, Shows};
use crate::element::Element;
use crate::theme::{Corner, Tone};
use crate::units::{fill, Axis, Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Slot, Status, Widget,
};

#[path = "split_sides.rs"]
mod sides;

/// 缝窄于这么多（逻辑像素）时，能拖的那条照这么宽，两边各压一点在两块上：一两像素宽的线拖不着。
const GRIP: f32 = 8.0;
/// 指针在缝上时画出来的那条线占缝长的几成。
const GRIP_LINE: f32 = 0.08;

pub(super) type ResizeAction<S> = Rc<dyn Fn(&mut S, f32)>;

/// 哪一块的大小由应用管。
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Start,
    /// 前一块，按占两块加起来的几成（0–1）管。
    StartShare,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Limits {
    /// 应用管的那一块多大（逻辑像素，沿着分的方向；[`Held::StartShare`] 时是几成）。
    at: f32,
    held: Held,
    gap: f32,
    /// 前一块、后一块最小，应用管的那一块最大。
    start_min: f32,
    end_min: f32,
    max: f32,
}

impl Limits {
    /// 总共 `total` 那么长（逻辑像素）时，应用管的那一块能有多大：放不下两边的最小时先保它。
    fn clamp(&self, wanted: f32, total: f32) -> f32 {
        let (own_min, other_min) = match self.held {
            Held::Start | Held::StartShare => (self.start_min, self.end_min),
            Held::End => (self.end_min, self.start_min),
        };
        let most = (total - self.gap - other_min).min(self.max);
        wanted.min(most).max(own_min)
    }

    /// 总共 `total` 那么长（逻辑像素）时，应用要的是多大。
    fn wanted(&self, total: f32) -> f32 {
        match self.held {
            Held::Start | Held::End => self.at,
            Held::StartShare => self.at * (total - self.gap),
        }
    }

    /// 应用管的那一块 `logical` 大时，照应用管它的办法报多少。
    fn reported(&self, logical: f32, total: f32) -> f32 {
        match self.held {
            Held::Start | Held::End => logical,
            Held::StartShare => logical / (total - self.gap),
        }
    }

    /// 指针沿着分的方向挪了 `moved`，应用管的那一块跟着变多少：后一块是往前拖变大。
    fn grown(&self, moved: f32) -> f32 {
        match self.held {
            Held::Start | Held::StartShare => moved,
            Held::End => -moved,
        }
    }
}

/// 缝的那一条（一两像素的线也有 [`GRIP`] 宽，居中跨在两块中间）多宽（物理像素）。
pub(super) fn grip_thickness(gap: f32, scale: f32) -> f32 {
    gap.max((GRIP * scale).round())
}

/// 两块（上面一格、下面一格）中间能拖的缝，交给自己排两块的控件（右边的面板栏）：`before`、`after` 是两块现在
/// 多大、最小多大，`gap` 是中间隔多远（逻辑像素）。拖着报前一块要多大；`on_resize` 是 `None` 时拖不动（两块都
/// 只剩最小）。
pub(super) fn grip<S: 'static>(
    axis: Axis,
    (before, before_min): (f32, f32),
    (after, after_min): (f32, f32),
    gap: f32,
    on_resize: Option<ResizeAction<S>>,
    on_resized: Option<ResizeAction<S>>,
) -> Element<S> {
    Element::new(Grip {
        axis,
        limits: Limits {
            at: before,
            held: Held::Start,
            gap,
            start_min: before_min,
            end_min: after_min,
            max: f32::INFINITY,
        },
        on_resize,
        on_resized,
        placed: (before, before + gap + after),
        grab: None,
        hover: Spring::new(0.0, SpringParams::FADE),
        painted: 0,
    })
}

/// 浮得起来的前一块（[`Split::floating`]）。
struct Float {
    corner: Corner,
    /// 浮起来时四周空多少（逻辑像素）。
    margin: f32,
    /// 浮起来几成（0–1）。颜色、窗口的圆角是主题在变，用同一档一起走完。
    lift: Spring,
}

impl Float {
    /// 这时四周空多少（逻辑像素）。
    fn margin(&self) -> f32 {
        self.margin * self.lift.value() as f32
    }

    /// 浮起来了，哪怕才一点。
    fn is_up(&self) -> bool {
        self.lift.value() > 0.0
    }

    /// 照现在浮起来几成装着 `content` 的面板；没有 `content` 是只换样子。
    fn panel<S: 'static>(&self, content: Option<Element<S>>) -> Element<S> {
        Panel {
            content,
            corner: self.corner,
            margin: self.margin(),
            lift: self.lift.value() as f32,
            bend: 0,
        }
        .into()
    }

    /// 换成 `wanted` 那样：落回边上时照原来的空、圆角走回去。
    fn turn_to(&mut self, wanted: Float) -> Change {
        if wanted.lift.target() > 0.0 {
            (self.corner, self.margin) = (wanted.corner, wanted.margin);
        }
        if self.lift.target() == wanted.lift.target() {
            return Change::NONE;
        }
        self.lift.set_target(wanted.lift.target());
        Change::ANIMATE | Change::LAYOUT | Change::PAINT
    }
}

pub struct Split<S: 'static> {
    axis: Axis,
    limits: Limits,
    on_resize: Option<ResizeAction<S>>,
    on_resized: Option<ResizeAction<S>>,
    /// 新描述带来的前后两块（不要的没有），交给树以后就空了。
    panes: [Option<Element<S>>; 2],
    sides: Sides,
    /// 前一块顶上的那一条和它最窄多宽（[`Split::header`]）；内容交给树以后就空了。
    header: Option<(Option<Element<S>>, f32)>,
    /// 上次排版应用管的那一块排出来多大、总共多长（逻辑像素）：给缝，拖的时候从这里加减。重新描述时没变
    /// 就不重排，得留着。
    placed: (f32, f32),
    /// 缝里画一条线。
    lined: bool,
    /// 前一块浮得起来（[`Split::floating`]）。
    float: Option<Float>,
    /// 上次排版前一块多大（物理像素，连同浮着时两边空的）：线画在它后面。
    start: f32,
}

/// 沿着 `axis` 分成两块（`Horizontal` 是左右，`Vertical` 是上下），中间隔一条缝。默认占满给它的地方，
/// 前一块 200 宽、两边最小 0，用 `.at(…)`（或 `.end_at(…)`）、`.min(…)` 改。收着的那一块给 `None`，剩下的占满：这时
/// 放前放后都行，说的方向、大小也不作数。
pub fn split<S: 'static>(
    axis: Axis,
    start: impl Into<Option<Element<S>>>,
    end: impl Into<Option<Element<S>>>,
) -> Split<S> {
    let panes = [start.into(), end.into()];
    Split {
        axis,
        limits: Limits {
            at: 200.0,
            held: Held::Start,
            gap: 0.0,
            start_min: 0.0,
            end_min: 0.0,
            max: f32::INFINITY,
        },
        on_resize: None,
        on_resized: None,
        sides: Sides::new(&panes),
        panes,
        header: None,
        placed: (0.0, 0.0),
        lined: false,
        float: None,
        start: 0.0,
    }
}

impl<S: 'static> Split<S> {
    /// 前一块多大（逻辑像素）。
    pub fn at(mut self, logical: f32) -> Self {
        self.limits.at = logical;
        self.limits.held = Held::Start;
        self
    }

    /// 前一块占两块加起来的几成（0–1）：窗口变大变小，两块按比例跟着变。这时拖缝报的也是几成。
    pub fn share(mut self, share: f32) -> Self {
        self.limits.at = share;
        self.limits.held = Held::StartShare;
        self
    }

    /// 后一块多大（逻辑像素）：右边的面板栏定宽，窗口变宽变窄是前一块跟着变。这时 `.max(…)` 管的、拖缝报的
    /// 都是后一块。
    pub fn end_at(mut self, logical: f32) -> Self {
        self.limits.at = logical;
        self.limits.held = Held::End;
        self
    }

    /// 两块中间隔多远（逻辑像素），缝就在这里面。
    pub fn gap(mut self, logical: f32) -> Self {
        self.limits.gap = logical;
        self
    }

    /// 两块中间画一条一像素宽的线。
    pub fn lined(mut self) -> Self {
        self.limits.gap = 1.0;
        self.lined = true;
        self
    }

    /// 前一块是能浮在后一块那张纸（[`Tone::Sheet`]）上面的面板（[`Tone::Rail`]，圆角 `corner`）：四周空 `margin`（逻辑
    /// 像素，不算在前一块的大小里）露出纸，后一块的内容能从它底下滑过去（[`crate::Strip::slides_under`]）。空的那一圈不
    /// 归它，点得到滑过去的内容。`margin` 是 0 时贴着边、不垫底，露着窗口底；两种换着变时一路浮起来、落回去。
    pub fn floating(mut self, margin: f32, corner: Corner) -> Self {
        let lifted = f64::from(u8::from(margin > 0.0));
        self.float = Some(Float {
            corner,
            margin,
            lift: Spring::new(lifted, SpringParams::FADE),
        });
        self
    }

    /// 前一块（浮得起来的侧栏）顶上放一条 `content`，和它一样宽。前一块滑走时这一条留在原处，收窄到 `least`（逻辑像素）为止，
    /// 压在后一块的左上角：窗口按钮不跟着侧栏跑掉。
    pub fn header(mut self, content: impl Into<Element<S>>, least: f32) -> Self {
        self.header = Some((Some(content.into()), least));
        self
    }

    fn floats(&self) -> bool {
        self.float.as_ref().is_some_and(Float::is_up)
    }

    /// 第 `index` 块装进滑得出去的一格；`None` 是正滑出去、里面照原样留着。
    fn pane(&self, index: usize, content: Option<Element<S>>) -> Element<S> {
        let shows = match index {
            0 => Shows::Tail,
            _ => Shows::Head,
        };
        let slot = sliding(self.axis, shows, content);
        let mut pane = match &self.float {
            Some(float) if index == 0 => float.panel(Some(slot)),
            Some(_) | None => slot,
        };
        pane.key = self.sides.key(index);
        pane
    }

    /// 前一块、后一块最小多大（逻辑像素）。
    pub fn min(mut self, start: f32, end: f32) -> Self {
        self.limits.start_min = start;
        self.limits.end_min = end;
        self
    }

    /// 应用管的那一块最大多大（逻辑像素）：侧栏拉得再宽也没用。
    pub fn max(mut self, logical: f32) -> Self {
        self.limits.max = logical;
        self
    }

    /// 拖缝时做什么：应用管的那一块要多大（逻辑像素，已经夹在最小、最大里），拖着每动一下报一次。
    pub fn on_resize(mut self, action: impl Fn(&mut S, f32) + 'static) -> Self {
        self.on_resize = Some(Rc::new(action));
        self
    }

    /// 拖完松开时做什么：应用管的那一块最后多大。要存下来的（写设置）在这里存，拖的半路不存。
    pub fn on_resized(mut self, action: impl Fn(&mut S, f32) + 'static) -> Self {
        self.on_resized = Some(Rc::new(action));
        self
    }

    fn grip(&self) -> Element<S> {
        Element::new(Grip {
            axis: self.axis,
            limits: self.limits,
            on_resize: self.on_resize.clone(),
            on_resized: self.on_resized.clone(),
            placed: self.placed,
            grab: None,
            hover: Spring::new(0.0, SpringParams::FADE),
            painted: 0,
        })
    }

    /// 沿着分的方向、横过来的方向：`(主, 交叉)` 换成 `(横, 竖)`。
    fn oriented<T>(&self, main: T, cross: T) -> (T, T) {
        match self.axis {
            Axis::Horizontal => (main, cross),
            Axis::Vertical => (cross, main),
        }
    }
}

impl<S: 'static> Widget<S> for Split<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Split<S> = newer(newer_widget);
        let mut change = Change::NONE;
        // 收着一块时说的方向、大小不作数：滑出去的那块照原来的样子。
        if incoming.panes.iter().all(Option::is_some) {
            let (was, wanted) = ((self.axis, self.limits), (incoming.axis, incoming.limits));
            change |= Change::layout_if(&was, &wanted);
            (self.axis, self.limits) = wanted;
            self.lined = incoming.lined;
        }
        self.panes = incoming.panes;
        change |= self.sides.turn_to(&mut self.panes);
        match (&mut self.float, incoming.float) {
            (Some(float), Some(wanted)) => change |= float.turn_to(wanted),
            (float, wanted) => *float = wanted,
        }
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        self.header = incoming.header;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let there = (0..2).filter(|index| self.sides.has(*index));
        let contents: Vec<_> = there
            .map(|index| (index, self.panes[index].take()))
            .collect();
        let mut children: Vec<Element<S>> = contents
            .into_iter()
            .map(|(index, content)| self.pane(index, content))
            .collect();
        children.extend(self.header.as_mut().and_then(|(content, _)| content.take()));
        children.push(self.grip());
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let own = constraints.inside(self.frame(), scale).max;
        let (total, cross) = self.oriented(own.width, own.height);
        let margin = self
            .float
            .as_ref()
            .map_or(0.0, |float| (float.margin() * scale).round());
        let room = total - 2.0 * margin;
        let wanted = self.limits.wanted(room / scale);
        let held = (self.limits.clamp(wanted, room / scale) * scale).round();
        let gap = (self.limits.gap * scale).round();
        let start = match self.limits.held {
            Held::Start | Held::StartShare => held,
            Held::End => (room - gap - held).max(0.0),
        };
        let at = start + 2.0 * margin;
        let rest = (total - at - gap).max(0.0);
        // 后一块滑出去时缝挪到底；前一块滑出去时它自己、缝一起往外挪。
        let away = self.sides.away();
        let (line, hidden) = match self.sides.moving() {
            0 => {
                let hidden = ((at + gap) * away).round();
                (at - hidden, hidden)
            }
            _ => (at + ((total - at) * away).round(), 0.0),
        };
        let end_at = line + gap;
        let left = (total - end_at).max(0.0);
        // 滑着的那块一直按整个那么大排，另一块占剩下的。
        let ((start, start_shown), end) = match self.sides.moving() {
            0 => ((start, line.max(0.0)), left),
            _ => ((line - 2.0 * margin, line - 2.0 * margin), rest),
        };
        let gone = |index| match index {
            0 => start_shown <= 0.0,
            _ => left <= 0.0,
        };
        let mut children = cx.children();
        if let Some(shut) = self.sides.shutting().filter(|index| gone(*index)) {
            children.remove(shut);
            cx.set_children(children.iter().copied().map(Slot::Keep).collect());
            self.sides.drop_shut();
        }
        let mut children = children.into_iter();
        if self.sides.has(0) {
            let mut node = children.next().expect("前一块在树上");
            let whole = self.oriented(start, cross - 2.0 * margin);
            match &self.float {
                Some(float) => {
                    let mut panel = float.panel(None);
                    panel.key = self.sides.key(0);
                    node = cx.update_child(node, panel);
                    cx.lift(node, float.is_up());
                    cx.measure(node, Constraints::tight(whole.0, whole.1));
                }
                None => {
                    let shown = self.oriented(start_shown, cross);
                    cx.measure(node, showing(shown, whole));
                }
            }
            let start_at = match self.float {
                Some(_) => self.oriented(margin - hidden, margin),
                None => (0.0, 0.0),
            };
            cx.place(node, start_at.0, start_at.1);
        }
        if self.sides.has(1) {
            let node = children.next().expect("后一块在树上");
            cx.confine(node, self.sides.has(0) && !self.floats());
            let whole = self.oriented(end, cross);
            cx.measure(node, showing(self.oriented(left.min(end), cross), whole));
            let end_at = self.oriented(end_at, 0.0);
            cx.place(node, end_at.0, end_at.1);
        }
        // 拖不动的缝（收着一块、正滑着、没给 `on_resize`）不占地方：不然贴着边的那一条挡着底下的点击。
        let (grip, grip_cross) = match self.on_resize {
            Some(_) if self.sides.is_open() => (grip_thickness(gap, scale), cross),
            Some(_) | None => (0.0, 0.0),
        };
        let grip_at = (at + gap / 2.0 - grip / 2.0).round();
        let grip_size = self.oriented(grip, grip_cross);
        self.placed = (held / scale, room / scale);
        self.start = line;
        if let Some((_, least)) = &self.header {
            let node = children.next().expect("顶上那一条在树上");
            let x = (margin * (1.0 - away)).round();
            let width = (line - margin - x).max((least * scale).round());
            let room = Constraints {
                min: Extent::new(width, 0.0),
                max: Extent::new(width, own.height),
            };
            cx.measure(node, room);
            cx.place(node, x, 0.0);
            cx.lift(node, self.floats());
        }
        let node = children.next().expect("缝一直在");
        let node = cx.update_child(node, self.grip());
        cx.measure(node, Constraints::tight(grip_size.0, grip_size.1));
        let grip_at = self.oriented(grip_at, 0.0);
        cx.place(node, grip_at.0, grip_at.1);
        own
    }

    fn ground(&self) -> Option<Tone> {
        self.floats().then_some(Tone::Sheet)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, start) = (cx.bounds, self.start as i32);
        if self.floats() {
            let (width, height) = self.oriented(start, i32::MAX);
            let under = Rect::new(
                bounds.x,
                bounds.y,
                width.min(bounds.width),
                height.min(bounds.height),
            );
            painter.clear(under, cx.grounds.sheet);
            cx.paint_glow_in(painter, under);
        }
        if !self.lined || !(self.sides.has(0) && self.sides.has(1)) {
            return;
        }
        let thickness = cx.px(self.limits.gap).round() as i32;
        let line = match self.axis {
            Axis::Horizontal => Rect::new(bounds.x + start, bounds.y, thickness, bounds.height),
            Axis::Vertical => Rect::new(bounds.x, bounds.y + start, bounds.width, thickness),
        };
        painter.fill_rect(line, cx.theme.palette.outline);
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let mut animation = Animation::IDLE;
        if let Some(float) = &mut self.float {
            let before = float.lift.value();
            float.lift.step(seconds);
            let now = float.lift.value();
            animation.change |= Change::layout_if(&before, &now) | Change::paint_if(&before, &now);
            animation.running |= !float.lift.is_settled();
        }
        if self.sides.step(seconds) {
            animation.change |= Change::LAYOUT;
            // 线、浮着的面板底下的纸是自己画的。
            if self.lined || self.floats() {
                animation.change |= Change::PAINT;
            }
        }
        animation.running |= !self.sides.is_settled();
        animation
    }
}

crate::into_element!(generic Split);

/// 滑着的一格露出来 `shown`，整个有 `whole` 那么大。
fn showing(shown: (f32, f32), whole: (f32, f32)) -> Constraints {
    Constraints {
        min: Extent::new(shown.0, shown.1),
        max: Extent::new(whole.0, whole.1),
    }
}

/// 两块中间能拖的那条：指针在上面时换成拖的光标、中间显一条细线，拖着报应用管的那一块要多大。
struct Grip<S: 'static> {
    axis: Axis,
    limits: Limits,
    on_resize: Option<ResizeAction<S>>,
    on_resized: Option<ResizeAction<S>>,
    /// 应用管的那一块现在排出来多大、两块加缝总共多长（逻辑像素）。
    placed: (f32, f32),
    /// 按下时指针沿着分的方向的位置、应用管的那一块多大，最后报的多大。
    grab: Option<(f64, f32, f32)>,
    hover: Spring,
    painted: u8,
}

impl<S: 'static> Grip<S> {
    fn along(&self, x: f64, y: f64) -> f64 {
        match self.axis {
            Axis::Horizontal => x,
            Axis::Vertical => y,
        }
    }
}

impl<S: 'static> Widget<S> for Grip<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Grip<S> = newer(newer_widget);
        self.axis = incoming.axis;
        self.limits = incoming.limits;
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        self.placed = incoming.placed;
        Change::NONE
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.max
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.painted == 0 {
            return;
        }
        let bounds = cx.bounds;
        let thickness = cx.px(1.0).round().max(1.0) as i32;
        let line = match self.axis {
            Axis::Horizontal => {
                let length = (bounds.height as f32 * GRIP_LINE).max(cx.px(24.0)) as i32;
                Rect::new(
                    bounds.x + (bounds.width - thickness) / 2,
                    bounds.y + (bounds.height - length) / 2,
                    thickness,
                    length,
                )
            }
            Axis::Vertical => {
                let length = (bounds.width as f32 * GRIP_LINE).max(cx.px(24.0)) as i32;
                Rect::new(
                    bounds.x + (bounds.width - length) / 2,
                    bounds.y + (bounds.height - thickness) / 2,
                    length,
                    thickness,
                )
            }
        };
        let muted = cx.theme.palette.muted;
        let alpha = f32::from(self.painted) / 255.0;
        painter.fill_rounded_rect(
            line,
            thickness as f32 / 2.0,
            muted.with_alpha(muted.a * alpha),
        );
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let Some(action) = self.on_resize.clone() else {
            return Status::Ignored;
        };
        match *event {
            Event::Hovered(inside) => {
                if self.grab.is_none() {
                    self.hover.set_target(f64::from(u8::from(inside)));
                }
                Status::Ignored
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                self.grab = Some((self.along(x, y), self.placed.0, self.placed.0));
                self.hover.set_target(1.0);
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                let along = self.along(x, y);
                match &mut self.grab {
                    Some((from, at, reported)) => {
                        let moved = ((along - *from) / f64::from(cx.scale())) as f32;
                        let wanted = self
                            .limits
                            .clamp(*at + self.limits.grown(moved), self.placed.1);
                        if wanted != *reported {
                            *reported = wanted;
                            let told = self.limits.reported(wanted, self.placed.1);
                            cx.update(|app| action(app, told));
                        }
                        Status::Handled
                    }
                    None => Status::Ignored,
                }
            }
            Event::PointerReleased { x, y, .. } => match self.grab.take() {
                Some((_, _, reported)) => {
                    let inside = cx.bounds().contains(x, y);
                    self.hover.set_target(f64::from(u8::from(inside)));
                    // 最后报的那次（排版可能还没跟上）。
                    if let Some(resized) = self.on_resized.clone() {
                        let told = self.limits.reported(reported, self.placed.1);
                        cx.update(|app| resized(app, told));
                    }
                    Status::Handled
                }
                None => Status::Ignored,
            },
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.hover.step(seconds);
        let painted = (self.hover.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        let change = Change::paint_if(&self.painted, &painted);
        self.painted = painted;
        Animation {
            change,
            running: !self.hover.is_settled(),
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        match (self.on_resize.is_some(), self.axis) {
            (false, _) => PointerShape::Default,
            (true, Axis::Horizontal) => PointerShape::ColumnResize,
            (true, Axis::Vertical) => PointerShape::RowResize,
        }
    }
}

crate::into_element!(generic Grip);
