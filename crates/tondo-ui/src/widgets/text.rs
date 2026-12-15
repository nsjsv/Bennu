//! 一行字，也可以分几段各自的颜色、粗细（搜索结果里标出匹配的字）。

use tondo::accesskit::{Node, Role};
use tondo::{Color, FontWeight, Painter, TextLine};

use crate::theme::{TextSize, Tone};
use crate::units::{Align, Constraints, Extent, Frame, Length};
use crate::widget::{newer, AccessCx, Change, LayoutCx, PaintCx, Widget};

#[derive(Clone, Debug, PartialEq)]
struct TextProps {
    content: String,
    /// 分段（[`rich_text`]）：各段到第几个字节、什么颜色粗细；空的是整行一样（不多一次分配）。
    spans: Vec<SpanStyle>,
    size: TextSize,
    /// 不设是这一档默认的粗细（[`TextSize::weight`]）。
    weight: Option<FontWeight>,
    tone: Tone,
    /// 在颜色角色上再乘的不透明度（选中行里淡一点的说明字）。
    opacity: f32,
    align: Align,
    frame: Frame,
}

/// 一段的颜色、粗细，没设的用整行的。
#[derive(Clone, Copy, Debug, PartialEq)]
struct SpanStyle {
    end: usize,
    tone: Option<Tone>,
    weight: Option<FontWeight>,
}

/// [`rich_text`] 里的一段。
pub struct Span {
    text: String,
    tone: Option<Tone>,
    weight: Option<FontWeight>,
}

pub fn span(text: impl Into<String>) -> Span {
    Span {
        text: text.into(),
        tone: None,
        weight: None,
    }
}

impl Span {
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = Some(weight);
        self
    }
}

/// 一行字。放不下时末尾省略。
pub struct Text {
    props: TextProps,
    /// 排好的字和排它时的物理字号：字号、缩放变了要重排。
    shaped: Option<(f32, TextLine)>,
}

pub fn text(content: impl Into<String>) -> Text {
    Text {
        props: TextProps {
            content: content.into(),
            spans: Vec::new(),
            size: TextSize::Body,
            weight: None,
            tone: Tone::Text,
            opacity: 1.0,
            align: Align::Start,
            frame: Frame::default(),
        },
        shaped: None,
    }
}

/// 一行里几段各自的颜色、粗细（搜索结果里标出匹配的字）。字号、整行的颜色、粗细照 [`text`] 那样设，
/// 段里没设的用整行的。放不下时末尾省略，省略号用截断处那一段的颜色。
pub fn rich_text(spans: impl IntoIterator<Item = Span>) -> Text {
    let mut content = String::new();
    let mut styles = Vec::new();
    // 空的段不占位置也画不出东西：标出开头、结尾的匹配时两头会有空段。
    for span in spans.into_iter().filter(|span| !span.text.is_empty()) {
        content.push_str(&span.text);
        styles.push(SpanStyle {
            end: content.len(),
            tone: span.tone,
            weight: span.weight,
        });
    }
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
}

impl<S: 'static> Widget<S> for Text {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::Label);
        node.set_label(self.props.content.as_str());
        Some(node)
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Text = newer(newer_widget);
        let old = &self.props;
        let new = &incoming.props;
        // 各段只换了颜色不用重排。
        let cuts = |props: &TextProps| {
            props
                .spans
                .iter()
                .map(|span| (span.end, span.weight))
                .collect::<Vec<_>>()
        };
        let reshape = old.content != new.content
            || old.size != new.size
            || old.weight() != new.weight()
            || (!new.spans.is_empty() && cuts(old) != cuts(new));
        let mut change = Change::paint_if(old, new);
        if reshape || old.frame != new.frame {
            change |= Change::LAYOUT;
        }
        if reshape {
            self.shaped = None;
        }
        self.props = incoming.props;
        change
    }

    fn frame(&self) -> Frame {
        self.props.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.of(self.props.size));
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            let props = &self.props;
            let line = if props.spans.is_empty() {
                cx.text().line(&props.content, size, props.weight())
            } else {
                let mut start = 0;
                let parts: Vec<(&str, FontWeight)> = props
                    .spans
                    .iter()
                    .map(|span| {
                        let part = &props.content[start..span.end];
                        start = span.end;
                        (part, span.weight.unwrap_or(props.weight()))
                    })
                    .collect();
                cx.text().rich_line(&parts, size)
            };
            self.shaped = Some((size, line));
        }
        let (_, line) = self.shaped.as_ref().expect("刚排好");
        let content = Extent::new(line.width().ceil(), line.height().ceil());
        constraints.fit(self.props.frame, content, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let Some((_, line)) = &self.shaped else {
            return;
        };
        let bounds = cx.bounds;
        let opacity = self.props.opacity;
        let color = |tone: Tone| {
            let color = cx.theme.palette.tone(tone);
            color.with_alpha(color.a * opacity)
        };
        let x = bounds.x
            + self
                .props
                .align
                .offset(bounds.width as f32, line.width())
                .round() as i32;
        let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
        if self.props.spans.is_empty() {
            let color = color(self.props.tone);
            line.draw_fitted(painter, cx.text, x, y, bounds.width, color);
            return;
        }
        let colors: Vec<Color> = self
            .props
            .spans
            .iter()
            .map(|span| color(span.tone.unwrap_or(self.props.tone)))
            .collect();
        line.draw_spans(painter, cx.text, (x, y), bounds.width, &colors);
    }
}

crate::into_element!(Text);
