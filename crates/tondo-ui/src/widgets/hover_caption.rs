//! 铺满的一块（照片）底边上的一句说明：指针停上来一会儿淡入，走开淡掉；应用说要留着的（选中了）一直在。挨着划过去的、滚动时
//! 从指针底下经过的不出，不会一路闪。没露着时不排它的字，也点不到：一屏几十张照片只排露着的那一句。

use std::time::Duration;

use tondo::{Spring, SpringParams};

use crate::element::Element;
use crate::units::{fill, Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

/// 停多久才出来：比要想一想才看的提示（[`super::tooltip`]）快得多。
const DELAY: Duration = Duration::from_millis(120);

pub struct HoverCaption<S: 'static> {
    content: Option<Element<S>>,
    caption: Option<Element<S>>,
    kept: bool,
    /// 指针在上面；停够了。
    hovered: bool,
    rested: bool,
    /// 0 → 1：露出来几成；排版时用的那一档。
    shown: Spring,
    painted: u8,
}

/// `content` 占满给的地方，指针停在上面时底边上浮出 `caption`。
pub fn hover_caption<S: 'static>(
    content: impl Into<Element<S>>,
    caption: impl Into<Element<S>>,
) -> HoverCaption<S> {
    HoverCaption {
        content: Some(content.into()),
        caption: Some(caption.into()),
        kept: false,
        hovered: false,
        rested: false,
        shown: Spring::new(0.0, SpringParams::FADE),
        painted: 0,
    }
}

impl<S: 'static> HoverCaption<S> {
    /// 指针不在也留着（选中了、正改着名）。一开始就留着的直接在那里，不淡入。
    pub fn kept(mut self, kept: bool) -> Self {
        self.kept = kept;
        self.shown = Spring::new(f64::from(u8::from(kept)), SpringParams::FADE);
        self.painted = self.look();
        self
    }

    fn look(&self) -> u8 {
        (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8
    }

    fn aim(&mut self) {
        let wanted = self.kept || self.rested;
        self.shown.set_target(f64::from(u8::from(wanted)));
    }
}

impl<S: 'static> Widget<S> for HoverCaption<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: HoverCaption<S> = newer(newer_widget);
        (self.content, self.caption) = (incoming.content, incoming.caption);
        if self.kept == incoming.kept {
            return Change::NONE;
        }
        self.kept = incoming.kept;
        self.aim();
        Change::ANIMATE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match (self.content.take(), self.caption.take()) {
            (Some(content), Some(caption)) => Children::New(vec![content, caption]),
            _ => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let own = constraints.max;
        let [content, caption] = cx.children()[..] else {
            unreachable!("一直是这两个")
        };
        cx.measure(content, Constraints::tight(own.width, own.height));
        cx.place(content, 0.0, 0.0);
        let hidden = self.painted == 0;
        if !hidden {
            let extent = cx.measure(caption, Constraints::new(own.width, own.height));
            cx.place(caption, 0.0, own.height - extent.height);
        }
        cx.fade(caption, f32::from(self.painted) / 255.0);
        cx.inert(caption, hidden);
        own
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::Hovered(true) => {
                self.hovered = true;
                cx.wake_after(DELAY);
            }
            Event::Hovered(false) => (self.hovered, self.rested) = (false, false),
            // 走开以后到点的不算。
            Event::Wake => self.rested = self.hovered,
            _ => return Status::Ignored,
        }
        self.aim();
        cx.invalidate(Change::ANIMATE);
        Status::Ignored
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.shown.step(seconds);
        let look = self.look();
        let change = Change::layout_if(&self.painted, &look);
        self.painted = look;
        Animation {
            change,
            running: !self.shown.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic HoverCaption);
