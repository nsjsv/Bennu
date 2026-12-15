//! 悬停提示：指针在控件上停半秒，下面浮出一句说明。已经有提示亮着（或刚收起不到半秒）时，指针
//! 换到别的控件上，它的提示几乎马上出：一排按钮挨个看说明，不用每个都等半秒。

use std::time::{Duration, Instant};

use tondo::{FontWeight, Painter, Spring, SpringParams, TextLine};

use super::jelly::{pop_scale, JellyPop};
use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, Layer, LayoutCx, PaintCx, Status, Widget,
};

/// 指针停多久才出提示；在挨个看的时候（见 [`Tips`]）只等这么一下，划过去的不出；收起以后
/// 这么久之内还算在挨个看。
const DELAY: Duration = Duration::from_millis(500);
const BROWSE_DELAY: Duration = Duration::from_millis(60);
const BROWSE_LINGER: Duration = Duration::from_millis(500);

/// 整个窗口的提示在不在「挨个看」：有提示亮着，或者刚收起不久。各个提示控件互相看不见，由框架
/// 记着。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Tips {
    #[default]
    Asleep,
    Showing,
    /// 收起了，到这个时刻之前还算在挨个看。
    Lingering(Instant),
}

impl Tips {
    pub(crate) fn awake(self, now: Instant) -> bool {
        match self {
            Tips::Asleep => false,
            Tips::Showing => true,
            Tips::Lingering(until) => now < until,
        }
    }

    /// 有个提示出来了（`true`）或收起了。
    pub(crate) fn shown(self, shown: bool, now: Instant) -> Tips {
        match (shown, self) {
            (true, _) => Tips::Showing,
            (false, Tips::Showing) => Tips::Lingering(now + BROWSE_LINGER),
            (false, other) => other,
        }
    }
}
/// 提示里字离四边多远（逻辑像素）。
const PADDING: (f32, f32) = (10.0, 5.0);
/// 弹出时冲过头最多大出去多少（逻辑像素），提示画出自己范围的这一圈：一句长提示冲过头也不被切。
const POP_ROOM: f32 = 5.0;

pub struct Tooltip<S: 'static> {
    /// 新描述带来的被说明的控件，交给树以后就空了。
    content: Option<Element<S>>,
    /// 被说明的控件要多大：父控件排版时问的是这个节点。
    content_frame: Frame,
    text: String,
    hovered: bool,
    focus_shown: bool,
    shown: Spring,
    painted: u8,
    /// 宽、高从小一点弹到原大，冲过头晃一下再落回。
    pop: JellyPop,
    painted_pop: (i32, i32),
}

/// 给 `content` 加一句悬停提示。
pub fn tooltip<S: 'static>(content: impl Into<Element<S>>, text: impl Into<String>) -> Tooltip<S> {
    Tooltip {
        content: Some(content.into()),
        content_frame: Frame::default(),
        text: text.into(),
        hovered: false,
        focus_shown: false,
        shown: Spring::new(0.0, SpringParams::FADE),
        painted: 0,
        pop: JellyPop::hidden(),
        painted_pop: JellyPop::hidden().look(),
    }
}

impl<S: 'static> Tooltip<S> {
    /// 指针在不在上面、焦点显没显在里面换了：有一样就过一会儿出提示，两样都没了收起。
    fn want(&mut self, hovered: bool, focus_shown: bool, cx: &mut EventCx<'_, S>) {
        let was = self.hovered || self.focus_shown;
        (self.hovered, self.focus_shown) = (hovered, focus_shown);
        match (was, hovered || focus_shown) {
            (false, true) => cx.wake_after(if cx.tips_awake() { BROWSE_DELAY } else { DELAY }),
            (true, false) => {
                if self.shown.target() > 0.0 {
                    cx.tip_shown(false);
                }
                self.shown.set_target(0.0);
                self.pop.shrink();
            }
            _ => {}
        }
    }

    fn bubble(&self) -> Element<S> {
        Element::new(Bubble {
            text: self.text.clone(),
            shown: self.painted,
            pop: self.painted_pop,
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
        cx.set_float((self.painted > 0).then(|| self.bubble()));
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            // 指针停在上面、键盘焦点显在里面的控件上（图标按钮没有字，用键盘的人也要看得到说明）都出提示。
            Event::Hovered(inside) => self.want(inside, self.focus_shown, cx),
            Event::ShowFocus(shown) => self.want(self.hovered, shown, cx),
            Event::Wake if self.hovered || self.focus_shown => {
                // 藏着时从小一点弹出来；还没淡完又回来就接着现在的样子长回去。
                if self.painted == 0 {
                    self.pop = JellyPop::hidden();
                }
                self.pop.grow();
                self.shown.set_target(1.0);
                cx.tip_shown(true);
            }
            _ => {}
        }
        Status::Ignored
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.shown.step(seconds);
        self.pop.step(seconds);
        let look = (
            (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8,
            self.pop.look(),
        );
        // 提示的样子在排版时交给它。
        let change = Change::layout_if(&(self.painted, self.painted_pop), &look);
        (self.painted, self.painted_pop) = look;
        Animation {
            change,
            running: !self.shown.is_settled() || !self.pop.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Tooltip);

/// 提示本身：反色的小圆角块。
struct Bubble {
    text: String,
    shown: u8,
    /// 绕中心横向、纵向缩放多少（×4096）。
    pop: (i32, i32),
    shaped: Option<(f32, TextLine)>,
}

impl<S: 'static> Widget<S> for Bubble {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Bubble = newer(newer_widget);
        let mut change = Change::paint_if(&(self.shown, self.pop), &(incoming.shown, incoming.pop));
        if self.text != incoming.text {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT;
        }
        self.text = incoming.text;
        self.shown = incoming.shown;
        self.pop = incoming.pop;
        change
    }

    fn layer(&self) -> Option<Layer> {
        Some(Layer::Tip)
    }

    fn reach(&self) -> f32 {
        POP_ROOM
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.caption);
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
        // 绕中心弹出来；冲过头最多大出去提示自己画出去的那一圈。
        let room = 2.0 * cx.px(POP_ROOM);
        let (pop_x, pop_y) = pop_scale(self.pop);
        let pop_x = pop_x.min(1.0 + room / bounds.width.max(1) as f32);
        let pop_y = pop_y.min(1.0 + room / bounds.height.max(1) as f32);
        painter.fill_rounded_rect_scaled(
            bounds,
            cx.px(cx.theme.radius.tip),
            (pop_x, pop_y),
            palette.inverse.with_alpha(alpha * 0.96),
        );
        let x = bounds.x + cx.px(PADDING.0).round() as i32;
        let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
        line.draw(painter, cx.text, x, y, palette.on_inverse.with_alpha(alpha));
    }
}

crate::into_element!(Bubble);
