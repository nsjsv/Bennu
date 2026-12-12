//! 一行字。

use tondo::{FontWeight, Painter, TextLine};

use crate::theme::Tone;
use crate::units::{Align, Constraints, Extent, Frame, Length};
use crate::widget::{newer, Change, LayoutCx, PaintCx, Widget};

#[derive(Clone, Debug, PartialEq)]
struct TextProps {
    content: String,
    /// 字号（逻辑像素）；`None` 用主题的正文字号。
    size: Option<f32>,
    weight: FontWeight,
    tone: Tone,
    /// 在颜色角色上再乘的不透明度（选中行里淡一点的说明字）。
    opacity: f32,
    align: Align,
    frame: Frame,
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
            size: None,
            weight: FontWeight::Regular,
            tone: Tone::Text,
            opacity: 1.0,
            align: Align::Start,
            frame: Frame::default(),
        },
        shaped: None,
    }
}

impl Text {
    pub fn size(mut self, logical: f32) -> Self {
        self.props.size = Some(logical);
        self
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.props.weight = weight;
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
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Text = newer(newer_widget);
        let old = &self.props;
        let new = &incoming.props;
        let reshape =
            old.content != new.content || old.size != new.size || old.weight != new.weight;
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
        let size = self.props.size.unwrap_or(cx.theme().body) * cx.scale();
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            let line = cx.text().line(&self.props.content, size, self.props.weight);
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
        let color = cx.theme.palette.tone(self.props.tone);
        let color = color.with_alpha(color.a * self.props.opacity);
        let x = bounds.x
            + self
                .props
                .align
                .offset(bounds.width as f32, line.width())
                .round() as i32;
        let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
        line.draw_fitted(painter, cx.text, x, y, bounds.width, color);
    }
}

crate::into_element!(Text);
