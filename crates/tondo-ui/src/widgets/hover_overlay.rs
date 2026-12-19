//! 盖在内容底部、指针一动就浮出来的一条（看视频时的播放条）：指针在上面挪就淡入，停下一会儿（或者出去了）就淡掉，
//! 内容露全。照 QuickTime、iOS 的播放器：不用非得挪到底部那一条，画面上哪里动一下都出来；指针停在条上、应用说要
//! 留着（拖着进度条、菜单开着、暂停着）时不收。淡掉以后条点不到、Tab 不到（[`LayoutCx::inert`]）。
//!
//! 条上的控件会把指针移动用掉，这里收不到：条自己包一层看着「指针在不在条上」，在就一直留着。

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tondo::Spring;

use super::press::GLIDE;

use crate::element::Element;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, Event, EventCx, LayoutCx, Status, Widget};

/// 指针停下多久收起。
pub const HOVER_OVERLAY_IDLE: Duration = Duration::from_millis(2500);

pub struct HoverOverlay<S: 'static> {
    content: Option<Element<S>>,
    overlay: Option<Element<S>>,
    /// 应用要它一直在（拖着进度条、菜单开着、暂停着）。
    keep: bool,
    idle: Duration,
    /// 收起时连光标一起藏（全屏看视频）。
    hide_pointer: bool,
    /// 0 → 1：浮出来几成。
    shown: Spring,
    /// 排、画都照它：一档浓淡（1/255）以内的变化不重排。
    painted: u8,
    /// 指针最近一次在这块上挪的时刻；出去了是 `None`。
    moved_at: Option<Instant>,
    /// 要过一个叫醒、还没到：不重复要。
    timing: bool,
    /// 指针在条上（条外面那层写）。
    over_overlay: Rc<Cell<bool>>,
}

/// `content` 占满给的地方，`overlay` 按自己的高度贴在底部、和内容一样宽。
pub fn hover_overlay<S: 'static>(
    content: impl Into<Element<S>>,
    overlay: impl Into<Element<S>>,
) -> HoverOverlay<S> {
    let over_overlay = Rc::new(Cell::new(false));
    HoverOverlay {
        content: Some(content.into()),
        overlay: Some(
            OverlayHost {
                content: Some(overlay.into()),
                hovered: over_overlay.clone(),
            }
            .into(),
        ),
        keep: false,
        idle: HOVER_OVERLAY_IDLE,
        hide_pointer: false,
        shown: Spring::new(0.0, GLIDE),
        painted: 0,
        moved_at: None,
        timing: false,
        over_overlay,
    }
}

impl<S: 'static> HoverOverlay<S> {
    /// 应用要条一直在（不管指针）。
    pub fn keep(mut self, keep: bool) -> Self {
        self.keep = keep;
        if keep {
            self.shown = Spring::new(1.0, GLIDE);
            self.painted = u8::MAX;
        }
        self
    }

    /// 指针停下多久收起（默认 [`HOVER_OVERLAY_IDLE`]）。
    pub fn idle(mut self, idle: Duration) -> Self {
        self.idle = idle;
        self
    }

    /// 收起时指针在这块上也藏起来（全屏看视频：画面上什么都不挡）；一动就和条一起出来。
    pub fn hide_pointer(mut self, hide: bool) -> Self {
        self.hide_pointer = hide;
        self
    }

    fn look(&self) -> u8 {
        (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8
    }

    /// 现在该不该露着：应用要留、指针在条上、指针在这块上挪了还没停够。
    fn wanted(&self, now: Instant) -> bool {
        self.keep
            || self.over_overlay.get()
            || self
                .moved_at
                .is_some_and(|moved| now.saturating_duration_since(moved) < self.idle)
    }
}

impl<S: 'static> Widget<S> for HoverOverlay<S> {
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: HoverOverlay<S> = newer(newer_widget);
        self.content = incoming.content;
        self.overlay = incoming.overlay;
        self.idle = incoming.idle;
        self.hide_pointer = incoming.hide_pointer;
        // 条外面那层换成新的一份，和这里共用新的「指针在不在条上」，接着记着现在的。
        incoming.over_overlay.set(self.over_overlay.get());
        self.over_overlay = incoming.over_overlay;
        if incoming.keep == self.keep {
            return Change::NONE;
        }
        self.keep = incoming.keep;
        match (self.keep, self.moved_at.is_some()) {
            (true, _) => self.shown.set_target(1.0),
            // 不再留着、指针还在上面：照指针停了多久收（刚松开进度条不马上收）。
            (false, true) => self.timing = false,
            (false, false) => self.shown.set_target(0.0),
        }
        Change::ANIMATE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match (self.content.take(), self.overlay.take()) {
            (Some(content), Some(overlay)) => Children::New(vec![content, overlay]),
            _ => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        Frame {
            width: crate::fill(),
            height: crate::fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let own = constraints.max;
        let children = cx.children().to_vec();
        let [content, overlay] = children[..] else {
            return own;
        };
        cx.measure(content, Constraints::tight(own.width, own.height));
        cx.place(content, 0.0, 0.0);
        let bar = cx.measure(
            overlay,
            Constraints {
                min: Extent::new(own.width, 0.0),
                max: own,
            },
        );
        cx.place(overlay, 0.0, own.height - bar.height);
        self.painted = self.look();
        cx.fade(overlay, f32::from(self.painted) / 255.0);
        cx.inert(overlay, self.painted == 0);
        own
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::PointerMoved { .. } => {
                self.moved_at = Some(cx.now());
                self.shown.set_target(1.0);
                self.timing = false;
                cx.invalidate(Change::ANIMATE);
                Status::Ignored
            }
            Event::Hovered(false) => {
                // 出了这一块也就出了条（条外面那层可能后收到）。
                self.moved_at = None;
                self.over_overlay.set(false);
                if !self.wanted(cx.now()) {
                    self.shown.set_target(0.0);
                }
                cx.invalidate(Change::ANIMATE);
                Status::Ignored
            }
            Event::Wake => {
                self.timing = false;
                if !self.wanted(cx.now()) {
                    self.moved_at = None;
                    self.shown.set_target(0.0);
                }
                cx.invalidate(Change::ANIMATE);
                Status::Ignored
            }
            _ => Status::Ignored,
        }
    }

    fn pointer_shape(&self) -> tondo::PointerShape {
        if self.hide_pointer && self.painted == 0 {
            tondo::PointerShape::Hidden
        } else {
            tondo::PointerShape::Default
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.shown.step(seconds);
        let look = self.look();
        let mut change = Change::NONE;
        if look != self.painted {
            change = Change::LAYOUT;
        }
        let settled = self.shown.is_settled();
        // 露着又不是应用要留的：过一会儿看看指针停够了没有（又动了就再等）。指针停在条上时不等：离开条回到画面上
        // 一动又会来这里，出了这一块直接收；不然停在条上每过一会儿就白醒一次。
        let wake = (settled
            && !self.timing
            && self.shown.value() > 0.5
            && !self.keep
            && !self.over_overlay.get())
        .then_some(self.idle);
        self.timing |= wake.is_some();
        Animation {
            change,
            running: !settled,
            wake,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic HoverOverlay);

/// 包在条外面的一层：指针在条上（包括条上的控件）时记下来。
pub(crate) struct OverlayHost<S: 'static> {
    content: Option<Element<S>>,
    hovered: Rc<Cell<bool>>,
}

impl<S: 'static> Widget<S> for OverlayHost<S> {
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: OverlayHost<S> = newer(newer_widget);
        self.content = incoming.content;
        // 指针还在条上：新的那份接着记着。
        incoming.hovered.set(self.hovered.get());
        self.hovered = incoming.hovered;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        match self.content.take() {
            Some(content) => Children::New(vec![content]),
            None => Children::Keep,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let Some(&content) = cx.children().first() else {
            return constraints.min;
        };
        let extent = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        Extent::new(extent.width.max(constraints.min.width), extent.height)
    }

    fn event(&mut self, event: &Event, _cx: &mut EventCx<'_, S>) -> Status {
        if let Event::Hovered(hovered) = event {
            self.hovered.set(*hovered);
        }
        Status::Ignored
    }
}

crate::into_element!(generic OverlayHost);
