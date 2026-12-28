//! 悬停提示：指针在控件上停半秒，下面浮出一句说明。每个控件都要停够半秒，挨着划过去的不出；按了键、按下了指针就收。

use std::time::Duration;

use tondo::{FontWeight, Painter, Rect, TextLine};

use super::appear::{Appear, Appearance};
use super::content::Content;
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, Layer, LayoutCx, PaintCx, Status, Widget,
};

/// 指针停多久才出提示。
pub(super) const DELAY: Duration = Duration::from_millis(500);
/// 提示里字离四边多远（逻辑像素）。
const PADDING: (f32, f32) = (10.0, 5.0);
/// 快捷键离说明多远（逻辑像素），比说明淡几成。
const KEYS_GAP: f32 = 10.0;
const KEYS_OPACITY: f32 = 0.6;
/// 出来时从控件那边滑多远（逻辑像素）。
const SLIDE: f32 = -4.0;

pub struct Tooltip<S: 'static> {
    /// 被说明的控件。
    content: Content<S>,
    text: String,
    keys: String,
    hovered: bool,
    focus_shown: bool,
    appear: Appear,
    painted: Appearance,
}

/// 给 `content` 加一句悬停提示。
pub fn tooltip<S: 'static>(content: impl Into<Element<S>>, text: impl Into<String>) -> Tooltip<S> {
    Tooltip {
        content: Content::new(content),
        text: text.into(),
        keys: String::new(),
        hovered: false,
        focus_shown: false,
        appear: Appear::hidden(),
        painted: Appearance::HIDDEN,
    }
}

impl<S: 'static> Tooltip<S> {
    /// 说明后面淡淡地写上快捷键。
    pub fn keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = keys.into();
        self
    }

    /// 指针在不在上面、焦点显没显在里面换了：有一样就过一会儿出提示，两样都没了收起。
    fn want(&mut self, hovered: bool, focus_shown: bool, cx: &mut EventCx<'_, S>) {
        let was = self.hovered || self.focus_shown;
        (self.hovered, self.focus_shown) = (hovered, focus_shown);
        match (was, hovered || focus_shown) {
            (false, true) => cx.wake_after(DELAY),
            (true, false) => self.appear.leave(),
            _ => {}
        }
    }

    fn bubble(&self) -> Element<S> {
        Element::new(Bubble {
            text: self.text.clone(),
            keys: self.keys.clone(),
            look: self.painted,
            shaped: None,
        })
    }
}

impl<S: 'static> Widget<S> for Tooltip<S> {
    fn accessible_name(&self) -> Option<&str> {
        Some(self.text.as_str())
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Tooltip<S> = newer(newer_widget);
        let change = Change::layout_if(&self.text, &incoming.text)
            | Change::layout_if(&self.keys, &incoming.keys);
        self.content = incoming.content;
        self.text = incoming.text;
        self.keys = incoming.keys;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let mut children = vec![self.content.take()];
        if self.painted != Appearance::HIDDEN {
            children.push(self.bubble());
        }
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        cx.set_float((self.painted != Appearance::HIDDEN).then(|| self.bubble()));
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            // 指针停在上面、键盘焦点显在里面的控件上（图标按钮没有字，用键盘的人也要看得到说明）都出提示。
            Event::Hovered(inside) => self.want(inside, self.focus_shown, cx),
            Event::ShowFocus(shown) => self.want(self.hovered, shown, cx),
            // 动手了就不再盖着下面的东西，指针出去再进来才又出；焦点引出来的留着。
            Event::HoverSpent => self.want(false, self.focus_shown, cx),
            Event::Wake if self.hovered || self.focus_shown => self.appear.come(),
            _ => {}
        }
        Status::Ignored
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.appear.step(seconds);
        let look = self.appear.look();
        // 提示的样子在排版时交给它。
        let change = Change::layout_if(&self.painted, &look);
        self.painted = look;
        Animation {
            change,
            running: !self.appear.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Tooltip);

/// 只有 `line` 一句时提示多大（物理像素）。
pub(super) fn tip_size(line: &TextLine, scale: f32) -> Extent {
    Extent::new(
        line.width().ceil() + 2.0 * PADDING.0 * scale,
        line.height().ceil() + 2.0 * PADDING.1 * scale,
    )
}

/// 在 `bounds` 画提示的底和 `line` 那一句，出来、收起时滑一点。返回那一句画在哪。
pub(super) fn paint_tip(
    painter: &mut Painter,
    cx: &mut PaintCx<'_>,
    bounds: Rect,
    line: &TextLine,
    look: Appearance,
) -> (i32, i32) {
    let palette = &cx.theme.palette;
    let alpha = look.opacity();
    let bounds = bounds.translate(0, look.offset(cx.px(SLIDE)));
    let radius = cx.px(cx.theme.radius.tip);
    painter.fill_rounded_rect(bounds, radius, palette.inverse.with_alpha(alpha * 0.96));
    let x = bounds.x + cx.px(PADDING.0).round() as i32;
    let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
    line.draw(painter, cx.text, x, y, palette.on_inverse.with_alpha(alpha));
    (x, y)
}

/// 提示本身：反色的小圆角块。
struct Bubble {
    text: String,
    keys: String,
    look: Appearance,
    /// 按多大的字排的、说明、快捷键（没有就是空的）。
    shaped: Option<(f32, TextLine, TextLine)>,
}

impl<S: 'static> Widget<S> for Bubble {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Bubble = newer(newer_widget);
        let mut change = Change::paint_if(&self.look, &incoming.look);
        if self.text != incoming.text || self.keys != incoming.keys {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.text = incoming.text;
        self.keys = incoming.keys;
        self.look = incoming.look;
        change
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Tip)
    }

    fn reach(&self) -> f32 {
        SLIDE.abs()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.caption);
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _, _)| *shaped_at != size)
        {
            let text = cx.text();
            let line = text.line(&self.text, size, FontWeight::Regular);
            let keys = text.line(&self.keys, size, FontWeight::Regular);
            self.shaped = Some((size, line, keys));
        }
        let (_, line, keys) = self.shaped.as_ref().expect("刚排好");
        let keys_width = match self.keys.is_empty() {
            true => 0.0,
            false => keys.width().ceil() + cx.px(KEYS_GAP),
        };
        let mut content = tip_size(line, cx.scale());
        content.width += keys_width;
        constraints.fit(Frame::default(), content, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (_, line, keys) = self.shaped.as_ref().expect("排过版才画");
        let palette = &cx.theme.palette;
        let alpha = self.look.opacity();
        let (x, y) = paint_tip(painter, cx, cx.bounds, line, self.look);
        let x = x + (line.width().ceil() + cx.px(KEYS_GAP)).round() as i32;
        let faint = palette.on_inverse.with_alpha(alpha * KEYS_OPACITY);
        keys.draw(painter, cx.text, x, y, faint);
    }
}

crate::into_element!(Bubble);
