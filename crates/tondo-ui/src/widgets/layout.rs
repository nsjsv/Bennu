//! 排布用的控件：横排、竖排、叠放、折行、瀑布流、容器、留白。

use tondo::Painter;

use crate::element::Element;
use crate::theme::{Corner, Tone};
use crate::units::{Align, Axis, Constraints, Edges, Extent, Frame, Length};
use crate::widget::{newer, Change, LayoutCx, PaintCx, Widget};

#[derive(Clone, Copy, Debug, PartialEq)]
struct StackProps {
    /// 横排、竖排；`None` 是叠放。
    axis: Option<Axis>,
    gap: f32,
    padding: Edges,
    /// 横排、竖排里是交叉方向的对齐；叠放里两个方向都按它。
    align: Align,
    frame: Frame,
}

/// 横排、竖排或叠放一组子控件。
pub struct Stack<S: 'static> {
    props: StackProps,
    children: Vec<Element<S>>,
}

/// 从上往下排。
pub fn column<S: 'static>(children: Vec<Element<S>>) -> Stack<S> {
    Stack::new(Some(Axis::Vertical), children)
}

/// 从左往右排。
pub fn row<S: 'static>(children: Vec<Element<S>>) -> Stack<S> {
    Stack::new(Some(Axis::Horizontal), children)
}

/// 叠在一起，后面的盖在前面的上面。
pub fn layers<S: 'static>(children: Vec<Element<S>>) -> Stack<S> {
    Stack::new(None, children)
}

impl<S: 'static> Stack<S> {
    fn new(axis: Option<Axis>, children: Vec<Element<S>>) -> Self {
        Self {
            props: StackProps {
                axis,
                gap: 0.0,
                padding: Edges::ZERO,
                align: Align::Start,
                frame: Frame::default(),
            },
            children,
        }
    }

    /// 子控件之间隔多远（逻辑像素）。
    pub fn gap(mut self, logical: f32) -> Self {
        self.props.gap = logical;
        self
    }

    pub fn padding(mut self, padding: impl Into<Edges>) -> Self {
        self.props.padding = padding.into();
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.props.align = align;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.props.frame.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.props.frame.height = height.into();
        self
    }
}

impl<S: 'static> From<Stack<S>> for Element<S> {
    fn from(stack: Stack<S>) -> Self {
        Element::with_children(StackWidget { props: stack.props }, stack.children)
    }
}

struct StackWidget {
    props: StackProps,
}

impl<S: 'static> Widget<S> for StackWidget {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: StackWidget = newer(newer_widget);
        let change = Change::layout_if(&self.props, &incoming.props);
        self.props = incoming.props;
        change
    }

    fn frame(&self) -> Frame {
        self.props.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        match self.props.axis {
            Some(axis) => linear(cx, &self.props, axis, constraints),
            None => overlay(cx, &self.props, constraints),
        }
    }
}

/// 沿一个方向排：先量按内容、固定的，剩下的空间按比例分给占满的，交叉方向按对齐摆。
fn linear<S: 'static>(
    cx: &mut LayoutCx<'_, S>,
    props: &StackProps,
    axis: Axis,
    constraints: Constraints,
) -> Extent {
    let scale = cx.scale();
    let padding = scaled(props.padding, scale);
    let (pad_main, pad_cross) = along(axis, padding.horizontal(), padding.vertical());
    let room = constraints.inside(props.frame, scale).max;
    let (max_main, max_cross) = along(axis, room.width, room.height);
    let room_main = (max_main - pad_main).max(0.0);
    let room_cross = (max_cross - pad_cross).max(0.0);
    let children = cx.children();
    let gaps = props.gap * scale * children.len().saturating_sub(1) as f32;
    let mut sizes = vec![Extent::ZERO; children.len()];
    let mut used = 0.0;
    let mut weights = 0.0;
    for (index, child) in children.iter().enumerate() {
        let frame = cx.frame_of(*child);
        if let Length::Fill(weight) = main_length(axis, frame) {
            weights += weight;
            continue;
        }
        let remaining = (room_main - gaps - used).max(0.0);
        let size = cx.measure(*child, constraints_along(axis, remaining, room_cross));
        used += along(axis, size.width, size.height).0;
        sizes[index] = size;
    }
    let free = (room_main - gaps - used).max(0.0);
    for (index, child) in children.iter().enumerate() {
        let frame = cx.frame_of(*child);
        let Length::Fill(weight) = main_length(axis, frame) else {
            continue;
        };
        let share = if free.is_finite() {
            free * weight / weights
        } else {
            f32::INFINITY
        };
        let size = cx.measure(*child, constraints_along(axis, share, room_cross));
        used += along(axis, size.width, size.height).0;
        sizes[index] = size;
    }
    let content_cross = sizes
        .iter()
        .map(|size| along(axis, size.width, size.height).1)
        .fold(0.0, f32::max);
    let (content_width, content_height) =
        along(axis, used + gaps + pad_main, content_cross + pad_cross);
    let own = constraints.fit(
        props.frame,
        Extent::new(content_width, content_height),
        scale,
    );
    let inner_cross = (along(axis, own.width, own.height).1 - pad_cross).max(0.0);
    let (start_main, start_cross) = along(axis, padding.left, padding.top);
    let mut cursor = start_main;
    for (child, size) in children.iter().zip(&sizes) {
        let (main, cross) = along(axis, size.width, size.height);
        let offset = start_cross + props.align.offset(inner_cross, cross);
        let (x, y) = along(axis, cursor, offset);
        cx.place(*child, x, y);
        cursor += main + props.gap * scale;
    }
    own
}

/// 叠在一起：每个子控件都在整块里量，按对齐摆。
fn overlay<S: 'static>(
    cx: &mut LayoutCx<'_, S>,
    props: &StackProps,
    constraints: Constraints,
) -> Extent {
    let scale = cx.scale();
    let padding = scaled(props.padding, scale);
    let inner = constraints
        .inside(props.frame, scale)
        .shrink(padding.horizontal(), padding.vertical());
    let children = cx.children();
    let sizes: Vec<Extent> = children
        .iter()
        .map(|child| cx.measure(*child, inner))
        .collect();
    let content = sizes.iter().fold(Extent::ZERO, |most, size| {
        Extent::new(most.width.max(size.width), most.height.max(size.height))
    });
    let padded = Extent::new(
        content.width + padding.horizontal(),
        content.height + padding.vertical(),
    );
    let own = constraints.fit(props.frame, padded, scale);
    let (room_width, room_height) = (
        own.width - padding.horizontal(),
        own.height - padding.vertical(),
    );
    for (child, size) in children.iter().zip(&sizes) {
        let x = padding.left + props.align.offset(room_width, size.width);
        let y = padding.top + props.align.offset(room_height, size.height);
        cx.place(*child, x, y);
    }
    own
}

fn scaled(edges: Edges, scale: f32) -> Edges {
    Edges {
        top: edges.top * scale,
        right: edges.right * scale,
        bottom: edges.bottom * scale,
        left: edges.left * scale,
    }
}

/// 按方向把（横, 竖）换成（主, 交叉），反过来也是它。
fn along<T>(axis: Axis, horizontal: T, vertical: T) -> (T, T) {
    match axis {
        Axis::Horizontal => (horizontal, vertical),
        Axis::Vertical => (vertical, horizontal),
    }
}

fn main_length(axis: Axis, frame: Frame) -> Length {
    along(axis, frame.width, frame.height).0
}

fn constraints_along(axis: Axis, main: f32, cross: f32) -> Constraints {
    let (width, height) = along(axis, main, cross);
    Constraints::new(width, height)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ContainerProps {
    padding: Edges,
    background: Option<Tone>,
    corner: Corner,
    border: Option<(Tone, f32)>,
    /// 底下的影子有多散（逻辑像素的 σ）。
    shadow: Option<f32>,
    align_x: Align,
    align_y: Align,
    frame: Frame,
}

/// 包一个子控件：留白、底色、圆角、边框、对齐。
pub struct Container<S: 'static> {
    props: ContainerProps,
    child: Option<Element<S>>,
}

pub fn container<S: 'static>(child: impl Into<Element<S>>) -> Container<S> {
    Container {
        props: ContainerProps {
            padding: Edges::ZERO,
            background: None,
            corner: Corner::Square,
            border: None,
            shadow: None,
            align_x: Align::Start,
            align_y: Align::Start,
            frame: Frame::default(),
        },
        child: Some(child.into()),
    }
}

impl<S: 'static> Container<S> {
    pub fn padding(mut self, padding: impl Into<Edges>) -> Self {
        self.props.padding = padding.into();
        self
    }

    pub fn background(mut self, tone: Tone) -> Self {
        self.props.background = Some(tone);
        self
    }

    pub fn corner(mut self, corner: Corner) -> Self {
        self.props.corner = corner;
        self
    }

    pub fn border(mut self, tone: Tone, logical_width: f32) -> Self {
        self.props.border = Some((tone, logical_width));
        self
    }

    /// 底下垫一层柔和的影子，`sigma` 越大越散。
    pub fn shadow(mut self, sigma: f32) -> Self {
        self.props.shadow = Some(sigma);
        self
    }

    pub fn center(mut self) -> Self {
        self.props.align_x = Align::Center;
        self.props.align_y = Align::Center;
        self
    }

    pub fn align_x(mut self, align: Align) -> Self {
        self.props.align_x = align;
        self
    }

    pub fn align_y(mut self, align: Align) -> Self {
        self.props.align_y = align;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.props.frame.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.props.frame.height = height.into();
        self
    }
}

impl<S: 'static> From<Container<S>> for Element<S> {
    fn from(container: Container<S>) -> Self {
        Element::with_children(
            ContainerWidget {
                props: container.props,
            },
            container.child.into_iter().collect(),
        )
    }
}

struct ContainerWidget {
    props: ContainerProps,
}

/// 影子往下偏多少（占 σ 的几成）：光从上面来。
const SHADOW_DROP: f32 = 0.3;

impl<S: 'static> Widget<S> for ContainerWidget {
    /// 有底色、边、影子才画。
    fn paints(&self) -> bool {
        let props = &self.props;
        props.background.is_some() || props.border.is_some() || props.shadow.is_some()
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ContainerWidget = newer(newer_widget);
        let props = &self.props;
        let sizing = (props.padding, props.align_x, props.align_y, props.frame);
        let incoming_sizing = (
            incoming.props.padding,
            incoming.props.align_x,
            incoming.props.align_y,
            incoming.props.frame,
        );
        let looks = (props.background, props.corner, props.border, props.shadow);
        let incoming_looks = (
            incoming.props.background,
            incoming.props.corner,
            incoming.props.border,
            incoming.props.shadow,
        );
        let change = Change::layout_if(&sizing, &incoming_sizing)
            | Change::paint_if(&looks, &incoming_looks);
        self.props = incoming.props;
        change
    }

    fn frame(&self) -> Frame {
        self.props.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let padding = scaled(self.props.padding, scale);
        let inner = constraints
            .inside(self.props.frame, scale)
            .shrink(padding.horizontal(), padding.vertical());
        let child = cx.children().first().copied();
        let content = child.map_or(Extent::ZERO, |child| cx.measure(child, inner));
        let padded = Extent::new(
            content.width + padding.horizontal(),
            content.height + padding.vertical(),
        );
        let own = constraints.fit(self.props.frame, padded, scale);
        if let Some(child) = child {
            let x = padding.left
                + self
                    .props
                    .align_x
                    .offset(own.width - padding.horizontal(), content.width);
            let y = padding.top
                + self
                    .props
                    .align_y
                    .offset(own.height - padding.vertical(), content.height);
            cx.place(child, x, y);
        }
        own
    }

    fn reach(&self) -> f32 {
        self.props
            .shadow
            .map_or(0.0, |sigma| sigma * (3.0 + SHADOW_DROP) + 1.0)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let radius = cx.corner(self.props.corner);
        if let Some(sigma) = self.props.shadow {
            let offset = cx.px(sigma * SHADOW_DROP).round() as i32;
            painter.draw_shadow(
                cx.bounds,
                offset,
                radius,
                cx.px(sigma),
                cx.theme.palette.shadow,
            );
        }
        if let Some(tone) = self.props.background {
            painter.fill_rounded_rect(cx.bounds, radius, cx.theme.palette.tone(tone));
            cx.paint_glow(painter);
        }
        if let Some((tone, width)) = self.props.border {
            painter.stroke_rounded_rect(
                cx.bounds,
                radius,
                cx.px(width),
                cx.theme.palette.tone(tone),
            );
        }
    }
}

/// 一块空白：给多大占多大。占满剩下的用 `fill()`。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    frame: Frame,
}

pub fn space(width: impl Into<Length>, height: impl Into<Length>) -> Space {
    Space {
        frame: Frame {
            width: width.into(),
            height: height.into(),
        },
    }
}

impl<S: 'static> Widget<S> for Space {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Space = newer(newer_widget);
        let change = Change::layout_if(self, &incoming);
        *self = incoming;
        change
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.fit(self.frame, Extent::ZERO, cx.scale())
    }
}

crate::into_element!(Space);

/// 分隔线的浓淡：和菜单里的分隔线一样淡，只把两样东西分开，不抢字的眼。
const RULE_ALPHA: f32 = 0.5;

/// 一条横的细线，占满给的宽。厚度取整到屏幕像素（放大 1.25 倍的屏上也是整一个像素）：按逻辑像素
/// 算会落在两个像素之间，画出来是一条糊的灰带。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rule;

pub fn rule() -> Rule {
    Rule
}

impl<S: 'static> Widget<S> for Rule {
    fn merge(&mut self, _newer_widget: Box<dyn Widget<S>>) -> Change {
        Change::NONE
    }

    fn frame(&self) -> Frame {
        Frame {
            width: Length::Fill(1.0),
            height: Length::Hug,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let line = Extent::new(0.0, scale.round().max(1.0));
        constraints.fit(Widget::<S>::frame(self), line, scale)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        painter.fill_rect(cx.bounds, cx.theme.palette.outline.with_alpha(RULE_ALPHA));
    }
}

crate::into_element!(Rule);

/// 从左往右排，一行放不下折到下一行。
pub struct Flow<S: 'static> {
    props: FlowProps,
    children: Vec<Element<S>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FlowProps {
    gap: f32,
    line_gap: f32,
    frame: Frame,
}

/// 从左往右排，放不下折行：一排按钮、一堆标签。
pub fn wrap<S: 'static>(children: Vec<Element<S>>) -> Flow<S> {
    Flow {
        props: FlowProps {
            gap: 0.0,
            line_gap: 0.0,
            frame: Frame {
                width: crate::units::fill(),
                height: Length::Hug,
            },
        },
        children,
    }
}

impl<S: 'static> Flow<S> {
    /// 左右隔多远；行与行之间默认也隔这么远。
    pub fn gap(mut self, logical: f32) -> Self {
        self.props.gap = logical;
        self.props.line_gap = logical;
        self
    }

    pub fn line_gap(mut self, logical: f32) -> Self {
        self.props.line_gap = logical;
        self
    }
}

impl<S: 'static> From<Flow<S>> for Element<S> {
    fn from(flow: Flow<S>) -> Self {
        Element::with_children(FlowWidget { props: flow.props }, flow.children)
    }
}

struct FlowWidget {
    props: FlowProps,
}

impl<S: 'static> Widget<S> for FlowWidget {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: FlowWidget = newer(newer_widget);
        let change = Change::layout_if(&self.props, &incoming.props);
        self.props = incoming.props;
        change
    }

    fn frame(&self) -> Frame {
        self.props.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let (gap, line_gap) = (cx.px(self.props.gap), cx.px(self.props.line_gap));
        let room = constraints.max.width;
        let (mut x, mut y, mut line_height, mut widest) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
        for child in cx.children() {
            let size = cx.measure(child, Constraints::new(room, constraints.max.height));
            if x > 0.0 && x + size.width > room {
                x = 0.0;
                y += line_height + line_gap;
                line_height = 0.0;
            }
            cx.place(child, x, y);
            widest = widest.max(x + size.width);
            x += size.width + gap;
            line_height = line_height.max(size.height);
        }
        constraints.fit(
            self.props.frame,
            Extent::new(widest, y + line_height),
            cx.scale(),
        )
    }
}

/// 瀑布流：按宽度分几列，每块依次放进当前最矮的那一列。
pub struct Masonry<S: 'static> {
    props: MasonryProps,
    children: Vec<Element<S>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MasonryProps {
    /// 每列至少多宽（逻辑像素），放不下就少分几列。
    min_column: f32,
    max_columns: usize,
    gap: f32,
}

pub fn masonry<S: 'static>(children: Vec<Element<S>>) -> Masonry<S> {
    Masonry {
        props: MasonryProps {
            min_column: 320.0,
            max_columns: 3,
            gap: 16.0,
        },
        children,
    }
}

impl<S: 'static> Masonry<S> {
    pub fn min_column(mut self, logical: f32) -> Self {
        self.props.min_column = logical;
        self
    }

    pub fn max_columns(mut self, count: usize) -> Self {
        self.props.max_columns = count.max(1);
        self
    }

    pub fn gap(mut self, logical: f32) -> Self {
        self.props.gap = logical;
        self
    }
}

impl<S: 'static> From<Masonry<S>> for Element<S> {
    fn from(masonry: Masonry<S>) -> Self {
        Element::with_children(
            MasonryWidget {
                props: masonry.props,
            },
            masonry.children,
        )
    }
}

struct MasonryWidget {
    props: MasonryProps,
}

impl<S: 'static> Widget<S> for MasonryWidget {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: MasonryWidget = newer(newer_widget);
        let change = Change::layout_if(&self.props, &incoming.props);
        self.props = incoming.props;
        change
    }

    fn frame(&self) -> Frame {
        Frame {
            width: crate::units::fill(),
            height: Length::Hug,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let (gap, min) = (cx.px(self.props.gap), cx.px(self.props.min_column));
        let width = constraints.max.width;
        let columns =
            (((width + gap) / (min + gap)).floor() as usize).clamp(1, self.props.max_columns);
        // 每列的两边各自取整：列宽差不到一个像素，最右一列正好贴着右边。整列宽一起往下取整的话，
        // 余下的几个像素全堆在右边，左右空得不一样。
        let edge = |index: usize| ((width + gap) * index as f32 / columns as f32).round();
        let mut bottoms = vec![0.0_f32; columns];
        for child in cx.children() {
            let column = (0..columns)
                .min_by(|a, b| bottoms[*a].total_cmp(&bottoms[*b]))
                .unwrap_or(0);
            let left = edge(column);
            let column_width = edge(column + 1) - gap.round() - left;
            let size = cx.measure(
                child,
                Constraints {
                    min: Extent::new(column_width, 0.0),
                    max: Extent::new(column_width, f32::INFINITY),
                },
            );
            cx.place(child, left, bottoms[column]);
            bottoms[column] += size.height + gap;
        }
        let height = bottoms.iter().copied().fold(0.0, f32::max) - gap;
        Extent::new(width, height.max(0.0))
    }
}
