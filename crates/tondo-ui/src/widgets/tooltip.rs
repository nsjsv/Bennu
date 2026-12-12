//! 悬停提示：指针在控件上停半秒，下面浮出一句说明。

use std::time::Duration;

use tondo::{FontWeight, Painter, Spring, SpringParams, TextLine};

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, Layer, LayoutCx, PaintCx, Slot, Status,
    Widget,
};

/// 指针停多久才出提示。
const DELAY: Duration = Duration::from_millis(500);
/// 提示里字离四边多远（逻辑像素）。
const PADDING: (f32, f32) = (10.0, 5.0);

pub struct Tooltip<S: 'static> {
    /// 新描述带来的被说明的控件，交给树以后就空了。
    content: Option<Element<S>>,
    /// 被说明的控件要多大：父控件排版时问的是这个节点。
    content_frame: Frame,
    text: String,
    hovered: bool,
    shown: Spring,
    painted: u8,
}

/// 给 `content` 加一句悬停提示。
pub fn tooltip<S: 'static>(content: impl Into<Element<S>>, text: impl Into<String>) -> Tooltip<S> {
    Tooltip {
        content: Some(content.into()),
        content_frame: Frame::default(),
        text: text.into(),
        hovered: false,
        shown: Spring::new(0.0, SpringParams::FADE),
        painted: 0,
    }
}

impl<S: 'static> Tooltip<S> {
    fn bubble(&self) -> Element<S> {
        Element::new(Bubble {
            text: self.text.clone(),
            shown: self.painted,
            shaped: None,
        })
    }
}

impl<S: 'static> Widget<S> for Tooltip<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Tooltip<S> = newer(newer_widget);
        let change = Change::layout_if(&self.text, &incoming.text);
        self.content = incoming.content;
        self.text = incoming.text;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着被说明的控件");
        self.content_frame = content.widget.frame();
        let mut children = vec![content];
        if self.painted > 0 {
            children.push(self.bubble());
        }
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        self.content_frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        match (self.painted > 0, cx.floats().first().copied()) {
            (true, Some(bubble)) => cx.update_child(bubble, self.bubble()),
            (true, None) => cx.set_children(vec![Slot::Keep(content), Slot::New(self.bubble())]),
            (false, Some(_)) => cx.set_children(vec![Slot::Keep(content)]),
            (false, None) => {}
        }
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::Hovered(inside) => {
                self.hovered = inside;
                if inside {
                    cx.wake_after(DELAY);
                } else {
                    self.shown.set_target(0.0);
                }
            }
            Event::Wake if self.hovered => self.shown.set_target(1.0),
            _ => {}
        }
        Status::Ignored
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.shown.step(seconds);
        let shown = (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        // 提示的样子在排版时交给它。
        let change = Change::layout_if(&self.painted, &shown);
        self.painted = shown;
        Animation {
            change,
            running: !self.shown.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Tooltip);

/// 提示本身：反色的小圆角块。
struct Bubble {
    text: String,
    shown: u8,
    shaped: Option<(f32, TextLine)>,
}

impl<S: 'static> Widget<S> for Bubble {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Bubble = newer(newer_widget);
        let mut change = Change::paint_if(&self.shown, &incoming.shown);
        if self.text != incoming.text {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.text = incoming.text;
        self.shown = incoming.shown;
        change
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Tip)
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.theme().caption * cx.scale();
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _)| *shaped_at != size)
        {
            self.shaped = Some((size, cx.text().line(&self.text, size, FontWeight::Regular)));
        }
        let (_, line) = self.shaped.as_ref().expect("刚排好");
        let content = Extent::new(
            line.width().ceil() + cx.px(2.0 * PADDING.0),
            line.height().ceil() + cx.px(2.0 * PADDING.1),
        );
        constraints.fit(Frame::default(), content, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (Some((_, line)), true) = (&self.shaped, self.shown > 0) else {
            return;
        };
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let alpha = f32::from(self.shown) / 255.0;
        painter.fill_rounded_rect(
            bounds,
            cx.px(cx.theme.radius.tip),
            palette.inverse.with_alpha(alpha * 0.96),
        );
        let x = bounds.x + cx.px(PADDING.0).round() as i32;
        let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
        line.draw(painter, cx.text, x, y, palette.on_inverse.with_alpha(alpha));
    }
}

crate::into_element!(Bubble);
