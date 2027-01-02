//! 一行字，也可以分几段各自的颜色、字体（搜索结果里标出匹配的字）。分段的写法（[`Span`]）多行的一段字
//! （[`crate::TextBlock`]）也用。

use std::ops::Range;

use tondo::accesskit::{Node, Role};
use tondo::{Color, FontStyle, FontWeight, Level, Painter, Rect, TextLine};

use super::appear::{Appear, Appearance};
use super::tooltip::Rested;
use crate::theme::{Corner, TextSize, Tone};
use crate::units::{Align, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

#[derive(Clone, Debug, PartialEq)]
struct TextProps {
    content: String,
    /// 分段（[`rich_text`]）：各段到第几个字节、什么样子；空的是整行一样（不多一次分配）。
    spans: Vec<SpanStyle>,
    size: TextSize,
    /// 不设是这一档默认的粗细（[`TextSize::weight`]）。
    weight: Option<FontWeight>,
    tone: Tone,
    /// 不跟颜色角色的颜色（标签色这类应用自己的色板）：设了就不用 `tone`，段里设了颜色角色的照段的。
    color: Option<Color>,
    /// 在颜色角色上再乘的不透明度（选中行里淡一点的说明字）。
    opacity: f32,
    align: Align,
    whole: Whole,
    /// 放不下时省略中间（文件名：开头和扩展名都看得到），不是末尾。只对整行一样的字。
    elide_middle: bool,
    frame: Frame,
}

/// 指针停一会儿，旁边浮出来的全文。
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Whole {
    /// 不说。
    Unsaid,
    /// 放不下、省略了才说，说的是原来的字。
    WhenCut,
    /// 写的是短的（「昨天 21:00」），全的另给。
    Given(String),
}

impl Whole {
    /// 写着 `content` 的字要说什么；`cut` 是放不下、省略了。
    pub(super) fn said<'a>(&'a self, content: &'a str, cut: bool) -> Option<&'a str> {
        match self {
            Self::Given(whole) => Some(whole),
            Self::WhenCut if cut => Some(content),
            Self::WhenCut | Self::Unsaid => None,
        }
    }
}

/// 一段的样子，没设的用整行（整段）的。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SpanStyle {
    /// 到第几个字节。
    pub(crate) end: usize,
    pub(crate) tone: Option<Tone>,
    pub(crate) weight: Option<FontWeight>,
    pub(crate) italic: bool,
    pub(crate) monospace: bool,
    pub(crate) strike: bool,
    pub(crate) level: Level,
    /// 字底下垫的一块（行内代码）。
    pub(crate) background: Option<Tone>,
    /// 垫的那一块描一圈边（键帽）。
    pub(crate) outlined: bool,
    /// 后面空出一点（[`tondo::GAP`]），不算在垫的那一块里。
    pub(crate) gap: bool,
}

impl SpanStyle {
    /// 排字用的字体，没设粗细的用 `weight`。
    pub(crate) fn font(&self, weight: FontWeight) -> FontStyle {
        FontStyle {
            weight: self.weight.unwrap_or(weight),
            italic: self.italic,
            monospace: self.monospace,
            level: self.level,
            gap: self.gap,
        }
    }

    /// 换了要重新排字的那部分：只换了颜色、底、删除线的不用重排。
    pub(crate) fn shaping(&self) -> (usize, Option<FontWeight>, FontStyle) {
        (self.end, self.weight, self.font(FontWeight::Regular))
    }
}

/// [`rich_text`]、[`crate::rich_paragraph`] 里的一段。
pub struct Span {
    text: String,
    style: SpanStyle,
}

pub fn span(text: impl Into<String>) -> Span {
    Span {
        text: text.into(),
        style: SpanStyle::default(),
    }
}

impl Span {
    pub fn tone(mut self, tone: Tone) -> Self {
        self.style.tone = Some(tone);
        self
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.style.weight = Some(weight);
        self
    }

    pub fn italic(mut self) -> Self {
        self.style.italic = true;
        self
    }

    /// 等宽字体（代码）。
    pub fn monospace(mut self) -> Self {
        self.style.monospace = true;
        self
    }

    /// 字底下垫一块（行内代码、标出的匹配）。
    pub fn background(mut self, tone: Tone) -> Self {
        self.style.background = Some(tone);
        self
    }
}

/// 几段连成整段字，各段的样子记下到第几个字节。空的段不占位置也画不出东西，跳过（标出开头、结尾的
/// 匹配时两头会有空段）。
pub(crate) fn join_spans(spans: impl IntoIterator<Item = Span>) -> (String, Vec<SpanStyle>) {
    let mut content = String::new();
    let mut styles = Vec::new();
    for span in spans.into_iter().filter(|span| !span.text.is_empty()) {
        content.push_str(&span.text);
        styles.push(SpanStyle {
            end: content.len(),
            ..span.style
        });
    }
    (content, styles)
}

/// 各段在整段字里的字节范围。
pub(crate) fn span_ranges(spans: &[SpanStyle]) -> impl Iterator<Item = (Range<usize>, &SpanStyle)> {
    let mut start = 0;
    spans.iter().map(move |span| {
        let range = start..span.end;
        start = span.end;
        (range, span)
    })
}

/// 各段垫的底（行内代码），画字之前画，按 `alpha` 淡（编辑器里块换样子时淡入）。`placed` 给出一段字在每一排上占的
/// 地方（窗口坐标，一排一块，和行一样高）。
pub(crate) fn paint_backgrounds(
    painter: &mut Painter,
    cx: &PaintCx<'_>,
    spans: &[SpanStyle],
    alpha: f32,
    placed: impl Fn(Range<usize>) -> Vec<Rect>,
) {
    for (range, span) in span_ranges(spans) {
        let Some(tone) = span.background else {
            continue;
        };
        let mut rects = placed(range);
        if let (Some(last), true) = (rects.last_mut(), span.gap) {
            let size = last.height as f32 / tondo::line_height(1.0);
            last.width -= (size * tondo::GAP).round() as i32;
        }
        for rect in rects {
            // 只垫字身那一截（行距不算），左右各多出一点，字不贴着底的边。
            let inset = (rect.height as f32 * 0.1).round() as i32;
            let pad = cx.px(2.0).round() as i32;
            let back = Rect::new(
                rect.x - pad,
                rect.y + inset,
                rect.width + 2 * pad,
                rect.height - 2 * inset,
            );
            let radius = cx
                .px(cx.theme.radius.of(Corner::Checkbox))
                .min(back.height as f32 / 2.0);
            let color = cx.theme.palette.tone(tone);
            painter.fill_rounded_rect(back, radius, color.with_alpha(color.a * alpha));
            if span.outlined {
                let edge = cx.theme.palette.outline;
                let edge = edge.with_alpha(edge.a * alpha);
                painter.stroke_rounded_rect(back, radius, cx.px(1.0), edge);
            }
        }
    }
}

/// 各段的删除线，画字之后画，和字一个颜色（`colors` 按段给）。`placed` 同 [`paint_backgrounds`]。
pub(crate) fn paint_strikes(
    painter: &mut Painter,
    cx: &PaintCx<'_>,
    spans: &[SpanStyle],
    colors: &[Color],
    placed: impl Fn(Range<usize>) -> Vec<Rect>,
) {
    let thickness = cx.px(1.0).round().max(1.0) as i32;
    for ((range, span), color) in span_ranges(spans).zip(colors) {
        if !span.strike {
            continue;
        }
        for rect in placed(range) {
            // 行高是字号的 1.35 倍，字身在中间：小写字母的半腰在行高的 58% 左右。
            let y = rect.y + (rect.height as f32 * 0.58).round() as i32 - thickness / 2;
            painter.fill_rect(Rect::new(rect.x, y, rect.width, thickness), *color);
        }
    }
}

/// 一行字。放不下时末尾省略。
pub struct Text {
    props: TextProps,
    /// 排好的字和排它时的物理字号：字号、缩放变了要重排。
    shaped: Option<(f32, TextLine)>,
    /// 字画到自己范围外面多远（逻辑像素）。
    overhang: f32,
    /// 放不下，省略了一截。
    cut: bool,
    /// 有人停过、全文还没收好时才有：绝大多数字从来没人停。
    rested: Option<Box<Rested>>,
    /// 读到了才写全的（[`awaited`]）才有。
    awaited: Option<Box<Awaited>>,
}

/// 读到了才写全的一行字写到哪了。
struct Awaited {
    /// 写着的是读到了的。
    read: bool,
    /// 写着的这一行来了几成；走着的那一行（空着的没有）正好反过来。
    came: Appear,
    look: Appearance,
    leaving: Option<TextLine>,
}

impl Awaited {
    /// 写着的换成新的一行，原来排好的是 `standing`。还没化完又换的，接着往新的化。
    fn turn(&mut self, standing: Option<TextLine>) {
        if self.came.is_settled() {
            self.leaving = standing;
            self.came = Appear::hidden();
            self.look = self.came.look();
        }
        self.came.come();
    }
}

/// 要等一会儿才写得全的一行字（文件多大、什么时候改的）：`read` 是读全了没有，没读全时 `content` 是现在写得出的，可以空着。
/// 换了字时化过去。写过读全了的，又说没读全（同一个文件夹重读一遍），照原来写着的留着，等到新的再换。
pub fn awaited(content: impl Into<String>, read: bool) -> Text {
    let came = Appear::shown();
    let awaited = Awaited {
        read,
        look: came.look(),
        came,
        leaving: None,
    };
    Text {
        awaited: Some(Box::new(awaited)),
        ..text(content)
    }
}

pub fn text(content: impl Into<String>) -> Text {
    Text {
        props: TextProps {
            content: content.into(),
            spans: Vec::new(),
            size: TextSize::Body,
            weight: None,
            tone: Tone::Text,
            color: None,
            opacity: 1.0,
            align: Align::Start,
            whole: Whole::Unsaid,
            elide_middle: false,
            frame: Frame::default(),
        },
        shaped: None,
        overhang: 0.0,
        cut: false,
        rested: None,
        awaited: None,
    }
}

/// 一行里几段各自的颜色、字体（搜索结果里标出匹配的字）。字号、整行的颜色、粗细照 [`text`] 那样设，
/// 段里没设的用整行的。放不下时末尾省略，省略号用截断处那一段的颜色。
pub fn rich_text(spans: impl IntoIterator<Item = Span>) -> Text {
    let (content, styles) = join_spans(spans);
    let mut line = text(content);
    line.props.spans = styles;
    line
}

impl TextProps {
    fn weight(&self) -> FontWeight {
        self.weight.unwrap_or(self.size.weight())
    }
}

impl Text {
    pub fn size(mut self, size: TextSize) -> Self {
        self.props.size = size;
        self
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.props.weight = Some(weight);
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.props.tone = tone;
        self.props.color = None;
        self
    }

    /// 用应用自己的颜色画（标签色这类不在颜色角色里的），代替 [`Self::tone`]。
    pub fn color(mut self, color: Color) -> Self {
        self.props.color = Some(color);
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.props.opacity = opacity;
        self
    }

    /// 在自己的范围里横着怎么放。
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

    /// 放不下时去掉中间、两头留着（「很长的名字…最后.png」）。分了段的字（[`rich_text`]）
    /// 还是省略末尾。
    pub fn elide_middle(mut self) -> Self {
        self.props.elide_middle = true;
        self
    }

    /// 放不下、省略了的，指针停一会儿浮出全文。
    pub fn whole_when_cut(mut self) -> Self {
        self.props.whole = Whole::WhenCut;
        self
    }

    /// 写的是短的（「昨天 21:00」），指针停一会儿浮出全的 `whole`。
    pub fn whole(mut self, whole: impl Into<String>) -> Self {
        self.props.whole = Whole::Given(whole.into());
        self
    }

    /// 换成 `incoming` 以前：它说还不知道、这里写着知道了的，就照这里写着的；不然换了字的化过去。
    fn await_or_turn(&mut self, incoming: &mut Self) -> Change {
        let (Some(standing), Some(coming)) = (&mut self.awaited, &incoming.awaited) else {
            return Change::NONE;
        };
        let (old, new) = (&self.props, &mut incoming.props);
        if standing.read && !coming.read {
            new.content.clone_from(&old.content);
            new.whole.clone_from(&old.whole);
            return Change::NONE;
        }
        standing.read = coming.read;
        if old.content == new.content {
            return Change::NONE;
        }
        standing.turn(self.shaped.take().map(|(_, line)| line));
        Change::ANIMATE
    }

    fn said(&self) -> Option<&str> {
        self.props.whole.said(&self.props.content, self.cut)
    }

    fn bubble<S: 'static>(&self) -> Option<crate::element::Element<S>> {
        self.rested.as_ref()?.bubble(self.said()?, "")
    }
}

impl<S: 'static> Widget<S> for Text {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::Label);
        node.set_label(self.props.content.as_str());
        Some(node)
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let mut incoming: Text = newer(newer_widget);
        let turned = self.await_or_turn(&mut incoming);
        let old = &self.props;
        let new = &incoming.props;
        // 各段只换了颜色不用重排。
        let cuts = |props: &TextProps| {
            props
                .spans
                .iter()
                .map(SpanStyle::shaping)
                .collect::<Vec<_>>()
        };
        let reshape = old.content != new.content
            || old.size != new.size
            || old.weight() != new.weight()
            || (!new.spans.is_empty() && cuts(old) != cuts(new));
        let mut change = turned | Change::paint_if(old, new);
        if reshape || old.frame != new.frame {
            change |= Change::LAYOUT;
        }
        if reshape {
            self.shaped = None;
        }
        self.props = incoming.props;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.bubble() {
            Some(bubble) => Children::New(vec![bubble]),
            None => Children::Given,
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if matches!(event, Event::Hovered(true)) && self.said().is_some() {
            self.rested.get_or_insert_with(|| Box::new(Rested::new()));
        }
        if let Some(rested) = &mut self.rested {
            rested.event(event, cx);
        }
        Status::Ignored
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let rested = match &mut self.rested {
            Some(rested) => rested.animate(seconds),
            None => Animation::IDLE,
        };
        let turning = |awaited: &&mut Box<Awaited>| !awaited.came.is_settled();
        let Some(awaited) = self.awaited.as_mut().filter(turning) else {
            return rested;
        };
        awaited.came.step(seconds);
        let look = awaited.came.look();
        let mut change = rested.change | Change::paint_if(&awaited.look, &look);
        awaited.look = look;
        if awaited.came.is_settled() {
            // 走掉的那一行可能比这一行长，画到了外面。
            awaited.leaving = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        Animation {
            change,
            running: rested.running || !awaited.came.is_settled(),
            ..rested
        }
    }

    fn frame(&self) -> Frame {
        self.props.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.px(cx.theme().text.of(self.props.size));
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            let props = &self.props;
            let line = if props.spans.is_empty() {
                cx.text().line(&props.content, size, props.weight())
            } else {
                let parts: Vec<(&str, FontStyle)> = span_ranges(&props.spans)
                    .map(|(range, span)| (&props.content[range], span.font(props.weight())))
                    .collect();
                cx.text().rich_line(&parts, size)
            };
            self.shaped = Some((size, line));
        }
        let (_, line) = self.shaped.as_ref().expect("刚排好");
        let content = Extent::new(line.width().ceil(), line.height().ceil());
        let size = constraints.fit(self.props.frame, content, cx.scale());
        let leaving = self
            .awaited
            .as_ref()
            .and_then(|awaited| awaited.leaving.as_ref());
        let beyond = leaving.map_or(0.0, |leaving| (leaving.width() - size.width).max(0.0));
        self.overhang = (line.overhang() + beyond) / cx.scale();
        self.cut = size.width.round() < content.width;
        if self.rested.is_some() {
            cx.set_float(self.bubble());
            self.rested.take_if(|rested| rested.is_gone());
        }
        size
    }

    fn reach(&self) -> f32 {
        self.overhang
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some((_, line)) = &self.shaped else {
            return;
        };
        let bounds = cx.bounds;
        let came = (self.awaited.as_ref()).map_or(1.0, |awaited| awaited.look.opacity());
        let opacity = self.props.opacity * came;
        let own = self.props.color;
        let color = |tone: Option<Tone>| {
            let color = match (tone, own) {
                (Some(tone), _) => cx.theme.palette.tone(tone),
                (None, Some(own)) => own,
                (None, None) => cx.theme.palette.tone(self.props.tone),
            };
            color.with_alpha(color.a * opacity)
        };
        let x = bounds.x
            + self
                .props
                .align
                .offset(bounds.width as f32, line.width())
                .round() as i32;
        let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
        if let Some(leaving) = self
            .awaited
            .as_ref()
            .and_then(|awaited| awaited.leaving.as_ref())
        {
            let faint = cx.theme.palette.tone(self.props.tone);
            let faint = faint.with_alpha(faint.a * self.props.opacity * (1.0 - came));
            let width = leaving.width();
            let x = bounds.x + self.props.align.offset(bounds.width as f32, width).round() as i32;
            leaving.draw_fitted(painter, cx.text, x, y, width.ceil() as i32, faint);
        }
        if self.props.spans.is_empty() {
            let color = color(None);
            match self.props.elide_middle {
                true => line.draw_middle_fitted(painter, cx.text, x, y, bounds.width, color),
                false => line.draw_fitted(painter, cx.text, x, y, bounds.width, color),
            }
            return;
        }
        let colors: Vec<Color> = self
            .props
            .spans
            .iter()
            .map(|span| color(span.tone))
            .collect();
        let spans = &self.props.spans;
        // 一行里一段占的地方：截断的部分不画到边外。
        let placed = |range: Range<usize>| {
            let span = spans.partition_point(|span| span.end <= range.start);
            let edges = line.span_edges(span);
            let place = |(left, right): (f32, f32)| {
                let right = right.min(bounds.width as f32);
                Rect::from_edges(
                    x + left.round() as i32,
                    y,
                    x + right.round() as i32,
                    y + line.height().round() as i32,
                )
            };
            edges.map(place).into_iter().collect()
        };
        paint_backgrounds(painter, cx, spans, 1.0, placed);
        line.draw_spans(painter, cx.text, (x, y), bounds.width, &colors);
        paint_strikes(painter, cx, spans, &colors, placed);
    }
}

crate::into_element!(Text);
