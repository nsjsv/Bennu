//! 悬停提示：指针在控件上停半秒，下面浮出一句说明。每个控件都要停够半秒，挨着划过去的不出；按了键、按下了指针就收。

use std::time::Duration;

use tondo::{Color, FontWeight, Painter, Paragraph, Rect, TextLine};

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
/// 一行最宽多宽（逻辑像素），再长就折行：最长的文件名也看得全。
const WIDEST_LINE: f32 = 440.0;

/// 停着引出来的一句话：停够半秒浮出来，走开、动手了收起。
pub(super) struct Rested {
    hovered: bool,
    focus_shown: bool,
    appear: Appear,
    painted: Appearance,
}

impl Rested {
    pub(super) fn new() -> Self {
        Self {
            hovered: false,
            focus_shown: false,
            appear: Appear::hidden(),
            painted: Appearance::HIDDEN,
        }
    }

    /// 收好了，也没有人停在上面。
    pub(super) fn is_gone(&self) -> bool {
        !self.hovered
            && !self.focus_shown
            && self.painted == Appearance::HIDDEN
            && self.appear.is_settled()
    }

    /// 指针在不在上面、焦点显没显在里面换了：有一样就过一会儿出提示，两样都没了收起。
    fn want<S: 'static>(&mut self, hovered: bool, focus_shown: bool, cx: &mut EventCx<'_, S>) {
        let was = self.hovered || self.focus_shown;
        (self.hovered, self.focus_shown) = (hovered, focus_shown);
        match (was, hovered || focus_shown) {
            (false, true) => cx.wake_after(DELAY),
            (true, false) => self.appear.leave(),
            _ => {}
        }
    }

    pub(super) fn event<S: 'static>(&mut self, event: &Event, cx: &mut EventCx<'_, S>) {
        match *event {
            // 指针停在上面、键盘焦点显在里面的控件上（图标按钮没有字，用键盘的人也要看得到说明）都出提示。
            Event::Hovered(inside) => self.want(inside, self.focus_shown, cx),
            Event::ShowFocus(shown) => self.want(self.hovered, shown, cx),
            // 动手了就不再盖着下面的东西，指针出去再进来才又出；焦点引出来的留着。
            Event::HoverSpent => self.want(false, self.focus_shown, cx),
            Event::Wake if self.hovered || self.focus_shown => self.appear.come(),
            _ => {}
        }
    }

    pub(super) fn animate(&mut self, seconds: f64) -> Animation {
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

    /// 露着的话，写着 `text` 的那一块，快捷键 `keys` 写在后面。
    pub(super) fn bubble<S: 'static>(&self, text: &str, keys: &str) -> Option<Element<S>> {
        (self.painted != Appearance::HIDDEN).then(|| {
            Element::new(Bubble {
                text: text.to_owned(),
                keys: keys.to_owned(),
                look: self.painted,
                shaped: None,
            })
        })
    }
}

pub struct Tooltip<S: 'static> {
    /// 被说明的控件。
    content: Content<S>,
    text: String,
    keys: String,
    rested: Rested,
}

/// 给 `content` 加一句悬停提示。
pub fn tooltip<S: 'static>(content: impl Into<Element<S>>, text: impl Into<String>) -> Tooltip<S> {
    Tooltip {
        content: Content::new(content),
        text: text.into(),
        keys: String::new(),
        rested: Rested::new(),
    }
}

impl<S: 'static> Tooltip<S> {
    /// 说明后面淡淡地写上快捷键。
    pub fn keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = keys.into();
        self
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
        let bubble = self.rested.bubble(&self.text, &self.keys);
        Children::New([self.content.take()].into_iter().chain(bubble).collect())
    }

    fn frame(&self) -> Frame {
        self.content.frame()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        cx.set_float(self.rested.bubble(&self.text, &self.keys));
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        self.rested.event(event, cx);
        Status::Ignored
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.rested.animate(seconds)
    }
}

crate::into_element!(generic Tooltip);

/// 只有 `line` 一句时提示多大（物理像素）。
pub(super) fn tip_size(line: &TextLine, scale: f32) -> Extent {
    padded((line.width(), line.height()), scale)
}

fn padded((width, height): (f32, f32), scale: f32) -> Extent {
    Extent::new(
        width.ceil() + 2.0 * PADDING.0 * scale,
        height.ceil() + 2.0 * PADDING.1 * scale,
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
    let (bounds, ink) = paint_ground(painter, cx, bounds, look);
    let x = bounds.x + cx.px(PADDING.0).round() as i32;
    let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
    line.draw(painter, cx.text, x, y, ink);
    (x, y)
}

/// 画提示的底，返回滑到了哪、上面的字什么颜色。
fn paint_ground(
    painter: &mut Painter,
    cx: &PaintCx<'_>,
    bounds: Rect,
    look: Appearance,
) -> (Rect, Color) {
    let palette = &cx.theme.palette;
    let alpha = look.opacity();
    let bounds = bounds.translate(0, look.offset(cx.px(SLIDE)));
    let radius = cx.px(cx.theme.radius.tip);
    painter.fill_rounded_rect(bounds, radius, palette.inverse.with_alpha(alpha * 0.96));
    (bounds, palette.on_inverse.with_alpha(alpha))
}

/// 提示本身：反色的小圆角块。
struct Bubble {
    text: String,
    keys: String,
    look: Appearance,
    /// 按多大的字排的、说明、快捷键（没有就是空的）。
    shaped: Option<(f32, Said, TextLine)>,
}

/// 说明排好的字：一行，太长的折成几行。
enum Said {
    Line(TextLine),
    Rows(Paragraph),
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
        let size = cx.px(cx.theme().text.caption);
        if self
            .shaped
            .as_ref()
            .is_none_or(|(shaped_at, _, _)| *shaped_at != size)
        {
            let widest = cx.px(WIDEST_LINE);
            let text = cx.text();
            let line = text.line(&self.text, size, FontWeight::Regular);
            let keys = text.line(&self.keys, size, FontWeight::Regular);
            let said = match line.width() > widest {
                true => {
                    let weight = FontWeight::Regular;
                    let mut rows = text.paragraph(&self.text, size, weight, Some(widest));
                    rows.hug();
                    Said::Rows(rows)
                }
                false => Said::Line(line),
            };
            self.shaped = Some((size, said, keys));
        }
        let (_, said, keys) = self.shaped.as_ref().expect("刚排好");
        let keys_width = match self.keys.is_empty() {
            true => 0.0,
            false => keys.width().ceil() + cx.px(KEYS_GAP),
        };
        let mut content = match said {
            Said::Line(line) => tip_size(line, cx.scale()),
            Said::Rows(rows) => padded((rows.width(), rows.height()), cx.scale()),
        };
        content.width += keys_width;
        constraints.fit(Frame::default(), content, cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (_, said, keys) = self.shaped.as_ref().expect("排过版才画");
        let line = match said {
            Said::Line(line) => line,
            Said::Rows(rows) => {
                let (bounds, ink) = paint_ground(painter, cx, cx.bounds, self.look);
                let x = bounds.x + cx.px(PADDING.0).round() as i32;
                let y = bounds.y + cx.px(PADDING.1).round() as i32;
                rows.draw(painter, cx.text, (x, y), ink);
                return;
            }
        };
        let palette = &cx.theme.palette;
        let alpha = self.look.opacity();
        let (x, y) = paint_tip(painter, cx, cx.bounds, line, self.look);
        let x = x + (line.width().ceil() + cx.px(KEYS_GAP)).round() as i32;
        let faint = palette.on_inverse.with_alpha(alpha * KEYS_OPACITY);
        keys.draw(painter, cx.text, x, y, faint);
    }
}

crate::into_element!(Bubble);
