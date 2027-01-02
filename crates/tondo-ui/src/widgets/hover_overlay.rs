//! 盖在内容底部、指针一动就浮出来的一条（看视频时的播放条），底是毛玻璃：指针在上面挪就淡入，停下一会儿（或者出去了）
//! 就淡掉，内容露全。不用非得挪到底部那一条，画面上哪里动一下都出来；指针停在条上、应用说要
//! 留着（拖着进度条、暂停着）、条上弹出的菜单开着时不收。刚出来时先露一会儿，让人知道有它。淡掉以后条点不到、
//! Tab 不到（[`LayoutCx::inert`]）。
//!
//! 条上的控件会把指针移动用掉，这里收不到：条自己包一层（[`OverlayHost`]）看着「指针在不在条上」，在就一直留着。玻璃
//! 也归这一层画。

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tondo::{Painter, Rect, Spring};

use super::layout::{cast_shadow, shadow_reach};
use super::{glass, press::GLIDE};

use crate::element::Element;
use crate::theme::{Corner, Tone};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

/// 条离底边、离两边至少多远（逻辑像素）。
const MARGIN: f32 = 16.0;
const CORNER: Corner = Corner::Popover;
/// 底下的页是白的，条也是白的：没有影子就看不出是一条。
const SHADOW: f32 = 10.0;

/// 指针停下多久收起。
pub const HOVER_OVERLAY_IDLE: Duration = Duration::from_millis(2500);

pub struct HoverOverlay<S: 'static> {
    content: Option<Element<S>>,
    overlay: Option<Element<S>>,
    /// 条收起时贴着底边的一条（[`HoverOverlay::resting`]）。
    resting: Option<Element<S>>,
    /// 应用要它一直在（拖着进度条、暂停着）。
    keep: bool,
    /// 条上弹出的菜单开着：指针进了菜单就算出了窗口，条收了菜单就没着落了。
    menu_open: bool,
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

/// `content` 占满给的地方，`overlay` 按自己的大小浮在底部正中：条两边的画面照样点得到、滚得动。
pub fn hover_overlay<S: 'static>(
    content: impl Into<Element<S>>,
    overlay: impl Into<Element<S>>,
) -> HoverOverlay<S> {
    HoverOverlay {
        content: Some(content.into()),
        overlay: Some(overlay.into()),
        resting: None,
        keep: false,
        menu_open: false,
        idle: HOVER_OVERLAY_IDLE,
        hide_pointer: false,
        shown: Spring::new(1.0, GLIDE),
        painted: u8::MAX,
        moved_at: None,
        timing: false,
        over_overlay: Rc::default(),
    }
}

impl<S: 'static> HoverOverlay<S> {
    /// 应用要条一直在（不管指针）。
    pub fn keep(mut self, keep: bool) -> Self {
        self.keep = keep;
        self
    }

    /// 条收起时贴着底边、和内容一样宽的一条（播到哪了的细线）：条淡掉它淡入，条出来它淡掉。只看不点。
    pub fn resting(mut self, line: impl Into<Element<S>>) -> Self {
        self.resting = Some(line.into());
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

    /// 照现在浮出来几成装着 `content` 的那一层；没有 `content` 是只换浓淡。
    fn host(&self, content: Option<Element<S>>) -> Element<S> {
        OverlayHost {
            content,
            hovered: self.over_overlay.clone(),
            shown: self.painted,
        }
        .into()
    }

    /// 现在该不该露着：应用要留、条上的菜单开着、指针在条上、指针在这块上挪了还没停够。
    fn wanted(&self, now: Instant) -> bool {
        self.keep
            || self.menu_open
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
        self.resting = incoming.resting;
        self.idle = incoming.idle;
        self.hide_pointer = incoming.hide_pointer;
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
            (Some(content), Some(overlay)) => Children::New(
                [content, self.host(Some(overlay))]
                    .into_iter()
                    .chain(self.resting.take())
                    .collect(),
            ),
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
        let [content, overlay, ref resting @ ..] = children[..] else {
            return own;
        };
        cx.measure(content, Constraints::tight(own.width, own.height));
        cx.place(content, 0.0, 0.0);
        self.painted = self.look();
        let overlay = cx.update_child(overlay, self.host(None));
        let margin = cx.px(MARGIN).round();
        let bar = cx.measure(
            overlay,
            Constraints {
                min: Extent::ZERO,
                max: Extent::new(
                    (own.width - 2.0 * margin).max(0.0),
                    (own.height - margin).max(0.0),
                ),
            },
        );
        cx.place(
            overlay,
            ((own.width - bar.width) / 2.0).round(),
            own.height - margin - bar.height,
        );
        let menu_open = cx.holds_menu(overlay);
        if menu_open != self.menu_open {
            // 菜单收了就重新计时，不马上收。
            self.menu_open = menu_open;
            self.timing = false;
            cx.animate();
        }
        cx.inert(overlay, self.painted == 0);
        if let [line] = resting[..] {
            let extent = cx.measure(line, Constraints::new(own.width, own.height));
            cx.place(line, 0.0, own.height - extent.height);
            cx.fade(line, f32::from(u8::MAX - self.painted) / 255.0);
            cx.inert(line, true);
        }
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
            && !self.menu_open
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

/// 包在条外面的一层：条底下的毛玻璃，指针在条上（包括条上的控件）时记下来。
pub(crate) struct OverlayHost<S: 'static> {
    /// 只换浓淡时没有，原来的不动。
    content: Option<Element<S>>,
    hovered: Rc<Cell<bool>>,
    /// 浮出来几成（几个 1/255）。玻璃和上面的东西分开淡，见 [`glass::developing`]。
    shown: u8,
}

impl<S: 'static> OverlayHost<S> {
    fn share(&self) -> f32 {
        f32::from(self.shown) / 255.0
    }
}

impl<S: 'static> Widget<S> for OverlayHost<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: OverlayHost<S> = newer(newer_widget);
        let change = match incoming.shown == self.shown {
            true => Change::NONE,
            false => Change::LAYOUT | Change::PAINT,
        };
        *self = incoming;
        change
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
        cx.fade(content, self.share());
        extent
    }

    fn reach(&self) -> f32 {
        shadow_reach(SHADOW)
    }

    fn ground(&self) -> Option<Tone> {
        Some(Tone::Popover)
    }

    fn backdrop(&self, bounds: Rect, scale: f32) -> Option<(Rect, Rect)> {
        (self.shown > 0).then(|| (bounds, glass::read_area(bounds, self.share(), scale)))
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.shown == 0 {
            return;
        }
        let radius = cx.corner(CORNER);
        let palette = &cx.theme.palette;
        let paper = glass::developing(palette.popover, palette.bar_tint, self.share(), cx.scale);
        cx.lay_glass(painter, cx.bounds, radius, paper);
        cast_shadow(painter, cx, cx.bounds, radius, (SHADOW, self.share()));
        painter.faded(cx.bounds, self.share(), |painter| {
            cx.paint_glow(painter, CORNER);
        });
    }

    fn event(&mut self, event: &Event, _cx: &mut EventCx<'_, S>) -> Status {
        if let Event::Hovered(hovered) = event {
            self.hovered.set(*hovered);
        }
        Status::Ignored
    }
}

crate::into_element!(generic OverlayHost);
