//! 单独的一条滚动条（竖着、横着都行）：给自己算位置、没有整篇多长的内容用（按需读的大文档按字节比例定滑块在哪）。样子和手感
//! 和滚动区的一样（指针来了悬停底铺成滑槽、滑块变粗弹一下，拖着时再深一档）；位置、滑块多长由应用给，拖到哪交回去。
//! 内容放不下了滑块淡入，又放得下了淡出。
//!
//! 只接按下、拖动、悬停：滚轮交给外面（盖在内容上时内容自己滚）。

use std::rc::Rc;

use tondo::{Axis, Rect, Spring, SpringParams};

use super::scroller::{Scroller, GUTTER};
use crate::units::{Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

type Dragged<S> = Rc<dyn Fn(&mut S, f64)>;

pub struct ScrollBar<S: 'static> {
    axis: Axis,
    position: f64,
    share: f64,
    on_drag: Option<Dragged<S>>,
    scroller: Scroller,
    /// 上次交给应用的位置：拖着没动不再交。
    reported: Option<f64>,
    /// 0 → 1：看得见。还没排过版是 `None`：头一次直接到位，不淡。
    shown: Option<Spring>,
    /// 内容放不下时看得见的占多少：淡出的路上滑块还是那么长。
    overflowing_share: f64,
}

/// 滑块在 `position`（0 是顶、最左，1 是底、最右），看得见的占全部的 `share`（0 到 1，滑块按它定多长；1 是全看得见、没有
/// 滑块）。
pub fn scroll_bar<S: 'static>(axis: Axis, position: f64, share: f64) -> ScrollBar<S> {
    let share = share.clamp(0.0, 1.0);
    ScrollBar {
        axis,
        position: position.clamp(0.0, 1.0),
        share,
        on_drag: None,
        scroller: Scroller::new(axis),
        reported: None,
        shown: None,
        overflowing_share: share,
    }
}

impl<S: 'static> ScrollBar<S> {
    /// 拖滑块、点滑槽时滑块到了哪（0 到 1）。
    pub fn on_drag(mut self, action: impl Fn(&mut S, f64) + 'static) -> Self {
        self.on_drag = Some(Rc::new(action));
        self
    }

    /// 按位置、长度换成滚动条认的内容长（逻辑像素）：看得见的是滑槽多长，全部按比例放大。
    fn arrange(&mut self, share: f64, length: f64, scale: f32) {
        let content = if share > 0.0 {
            length / share
        } else {
            length * 1e6
        };
        self.scroller.arrange(content, length, scale);
        if !self.scroller.grabbing() {
            self.scroller
                .hold(self.position * (content - length).max(0.0));
            self.scroller.arrange(content, length, scale);
        }
    }
}

impl<S: 'static> Widget<S> for ScrollBar<S> {
    /// 只摆滑块，自己不画（滑槽是悬停底画的）。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ScrollBar<S> = newer(newer_widget);
        let change = Change::layout_if(
            &(self.position, self.share),
            &(incoming.position, incoming.share),
        );
        self.position = incoming.position;
        self.share = incoming.share;
        self.on_drag = incoming.on_drag;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(vec![self.scroller.thumb_element()])
    }

    fn frame(&self) -> Frame {
        let (thick, long) = (Length::Fixed(GUTTER), Length::Fill(1.0));
        let (width, height) = match self.axis {
            Axis::Vertical => (thick, long),
            Axis::Horizontal => (long, thick),
        };
        Frame { width, height }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let own = constraints.fit(Widget::<S>::frame(self), Extent::ZERO, scale);
        let length = match self.axis {
            Axis::Vertical => own.height,
            Axis::Horizontal => own.width,
        };
        let overflows = self.share < 1.0;
        if overflows {
            self.overflowing_share = self.share;
        }
        let target = f64::from(u8::from(overflows));
        let shown = self
            .shown
            .get_or_insert_with(|| Spring::new(target, SpringParams::FADE));
        if shown.target() != target {
            shown.set_target(target);
            cx.animate();
        }
        let gone = !overflows && shown.is_settled();
        let opacity = shown.value().clamp(0.0, 1.0) as f32;
        let share = if gone { 1.0 } else { self.overflowing_share };
        self.arrange(share, f64::from(length / scale), scale);
        let rail = cx.children()[0];
        let gutter = Rect::new(0, 0, own.width.round() as i32, own.height.round() as i32);
        self.scroller.place_thumb(cx, rail, gutter);
        cx.fade(cx.children()[0], opacity);
        own
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if matches!(event, Event::Scroll { .. }) {
            return Status::Ignored;
        }
        let status = self.scroller.event(event, cx, 0.0);
        if self.scroller.grabbing() {
            let fraction = self.scroller.fraction();
            if self.reported != Some(fraction) {
                self.reported = Some(fraction);
                if let Some(action) = self.on_drag.clone() {
                    cx.update(move |app| action(app, fraction));
                }
            }
        } else {
            self.reported = None;
        }
        status
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let mut animation = self.scroller.animate(seconds);
        if let Some(shown) = self.shown.as_mut().filter(|shown| !shown.is_settled()) {
            shown.step(seconds);
            animation.change |= Change::LAYOUT;
            animation.running |= !shown.is_settled();
        }
        animation
    }
}

crate::into_element!(generic ScrollBar);
