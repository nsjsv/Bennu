//! 滚动区和列表共用的滚动：滚轮平滑滚、触控板跟手加松手惯性、拖滚动条，以及滚动条滑块。
//! 一个方向一份，横竖都能滚的（详细列表）各一份。
//!
//! 滚动条和别的能点的控件一个手感（2026-12-15 用户：「滚动条……跟我们的风格不太一样」）：指针到了那一条上，窗口那一块
//! 悬停底飞过来铺成一条圆头的滑槽（[`Rail`]），滑块在里面变粗、变深，像打勾那样弹一下；按住拖的时候再深一档。原来
//! 只是滑块自己变粗变深，悬停底不来，和开关、按钮、行都不一样。
//!
//! 侧栏里的平时藏着（[`Scroller::hide_at_rest`]），别处内容放不下就一直显示。

use std::time::{Duration, Instant};

use tondo::{
    Axis, Color, Inertia, Key, Painter, PointerButton, Rect, ScrollDelta, Spring, SpringParams,
};

use super::jelly::BOUNCE;
use super::press::{quantize, GLIDE};
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::{Palette, Theme};
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Status, Widget};

/// 横着滚的控件，有 `slid` 宽（物理像素）滚过去的内容滑到了左边浮着的面板底下：内容一共露在哪
/// （[`Widget::clip_area`]）。
pub(crate) fn slid_out(bounds: Rect, slid: i32) -> Rect {
    Rect::from_edges(bounds.x - slid, bounds.y, bounds.right(), bounds.bottom())
}

/// 离上下边这么近（逻辑像素）就开始自动滚（拉框、拖着选字）：窗口占满屏时指针出不去，得在里面留一条。
const SCROLL_ZONE: f64 = 32.0;
/// 自动滚的速度：每伸进去（或伸出去）1 逻辑像素，每秒滚这么多逻辑像素。
const SCROLL_SPEED: f64 = 20.0;
/// 最快每秒滚多少逻辑像素：拉出去很远也看得清滚过了什么。
const MAX_SCROLL_SPEED: f64 = 4000.0;

/// 拉框、拖着选字时指针在 `y`（物理像素），看得见的那一截从 `edges.0` 到 `edges.1`：每秒自动滚多少逻辑像素，往上是负
/// 的，不在边上是零。
pub(crate) fn edge_speed(edges: (i32, i32), y: f64, scale: f32) -> f64 {
    let scale = f64::from(scale);
    let zone = SCROLL_ZONE * scale;
    let above = f64::from(edges.0) + zone - y;
    let below = y - (f64::from(edges.1) - zone);
    let depth = if above > 0.0 {
        -above
    } else if below > 0.0 {
        below
    } else {
        0.0
    };
    (depth / scale * SCROLL_SPEED).clamp(-MAX_SCROLL_SPEED, MAX_SCROLL_SPEED)
}

/// 留给滚动条的一条有多宽（逻辑像素，竖着滚的在右边，横着滚的在下边）。内容不伸进去，滑块不盖字。
pub(crate) const GUTTER: f32 = 14.0;
/// 滑槽上下各缩进多少，滑块不贴着滚动区的边。
const TRACK_INSET: f32 = 4.0;
const THUMB_WIDTH: f32 = 6.0;
/// 指针移到滚动条那一条上时滑块加宽多少，好拖。
const THUMB_GROWTH: f32 = 4.0;
/// 悬停底铺的那条滑槽比留给滚动条的那一条横着各窄多少、两头各缩进多少（逻辑像素）：变粗的滑块（10）在 14 宽的那一条
/// 里，两边各空一点，看得出是垫在滑槽里。
const TROUGH_INSET: (f32, f32) = (1.0, 2.0);
const THUMB_MIN_LENGTH: f32 = 36.0;
/// 翻一页翻看得见的长度的这么多：留一截上一屏的，读着接得上。
const PAGE_SHARE: f64 = 0.9;
/// 平时藏着的滚动条，不滚、不碰以后再留这么久才淡掉。
const BAR_LINGER: Duration = Duration::from_secs(1);
/// 触控板两次滑动隔得比这久，就不算同一次滑动，速度从头算。
const VELOCITY_RESET_SECONDS: f64 = 0.1;

/// 一个方向上滚动的状态。偏移按逻辑像素记：缩放变了，看到的还是同一块内容。
pub(crate) struct Scroller {
    axis: Axis,
    offset: Spring,
    inertia: Option<Inertia>,
    touch_velocity: f64,
    last_touch: Option<Instant>,
    /// 0 → 1：指针在滚动条那一条上（变粗时冲过头一点）。
    gutter_hover: Spring,
    /// 0 → 1：按住滑块在拖。
    held: Spring,
    /// 正在拖滑块：按下的地方离滑块顶多远（物理像素）。
    grab: Option<f64>,
    /// 上次排版定的最多滚多远、看得见的长度（逻辑像素）。
    max_offset: f64,
    viewport: f64,
    scale: f32,
    /// 上次排版给滚动条的那一条（物理像素，相对控件左上角）。
    gutter: Rect,
    /// 上次排版用的偏移（物理像素，取整）和滑块的样子（悬停、按住，按 [`quantize`]；多浓，按 1/255）：动画只在它们变了时
    /// 才要重排。
    placed: (i64, i32, i32, u8),
    /// 平时藏着、滚的时候才出来的滚动条；没有就是一直显示。
    hiding: Option<HidingBar>,
    /// 人挪的（滚轮、触控板、拖滑块、按键、拖到边上自动滚），不是直接设到哪（[`Self::hold`]）；看过就清掉。
    moved: bool,
    /// 正滚去、停在末尾的时候内容变高了（[`Self::follow`]）：下次排版量出新的末尾，接着滚到那里。
    to_end: bool,
}

impl Scroller {
    pub(crate) fn new(axis: Axis) -> Self {
        Self {
            axis,
            offset: Spring::new(0.0, SpringParams::SCROLL),
            inertia: None,
            touch_velocity: 0.0,
            last_touch: None,
            gutter_hover: Spring::new(0.0, GLIDE),
            held: Spring::new(0.0, GLIDE),
            grab: None,
            max_offset: 0.0,
            viewport: 0.0,
            scale: 1.0,
            gutter: Rect::default(),
            placed: (0, 0, 0, u8::MAX),
            hiding: None,
            moved: false,
            to_end: false,
        }
    }

    /// 滚动条平时藏着：滚起来、指针到了那一条上才淡入，停下一会儿淡出。那一条宽 `room`（逻辑像素）。
    pub(crate) fn hide_at_rest(&mut self, room: f32) {
        self.hiding = Some(HidingBar::new(room));
    }

    /// 新描述要的是常驻的还是平时藏着的；还是藏着的就接着现在的淡入淡出。
    pub(crate) fn follow_bar(&mut self, incoming: Scroller) {
        match (&mut self.hiding, incoming.hiding) {
            (Some(current), Some(incoming)) => current.room = incoming.room,
            (_, incoming) => self.hiding = incoming,
        }
    }

    /// 留给滚动条的那一条有多宽（逻辑像素）。
    pub(crate) fn room(&self) -> f32 {
        self.hiding.as_ref().map_or(GUTTER, |bar| bar.room)
    }

    pub(crate) fn scale(&self) -> f32 {
        self.scale
    }

    /// 上次问以后人挪过没有。
    pub(crate) fn take_moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// 人挪到了 `offset`。
    fn move_to(&mut self, offset: f64) {
        let moves = offset != self.offset.value();
        self.moved |= moves;
        if let Some(bar) = &mut self.hiding {
            bar.nudged |= moves;
        }
        self.offset.jump_to(offset);
    }

    fn look(&self) -> (i64, i32, i32, u8) {
        let offset = (self.offset.value() * f64::from(self.scale)).round() as i64;
        (
            offset,
            quantize(self.gutter_hover.value()),
            quantize(self.held.value()),
            self.hiding.as_ref().map_or(u8::MAX, HidingBar::alpha),
        )
    }

    /// 指针在滚动条那一条上。
    pub(crate) fn gutter_hovered(&self) -> bool {
        self.gutter_hover.target() > 0.0
    }

    /// 指针到了、离开滚动条那一条：变粗时像打勾那样弹一下，变细时平平地回去。
    fn hover(&mut self, inside: bool) {
        let target = f64::from(u8::from(inside));
        if self.gutter_hover.target() != target {
            self.gutter_hover
                .retune(if inside { BOUNCE } else { GLIDE });
            self.gutter_hover.set_target(target);
        }
    }

    /// 滑块的颜色（[`thumb_color`]）。
    fn thumb_ink(&self, palette: &Palette) -> Color {
        let (_, hover, held, _) = self.placed;
        thumb_color(palette, hover as f32 / 4096.0, held as f32 / 4096.0)
    }

    /// 排版时调：记下内容和看得见的长度（逻辑像素），内容变短了把偏移夹回来。返回内容往上
    /// 挪多少（物理像素，整数：子控件整体挪整数个像素，框架才能直接挪像素）。
    pub(crate) fn arrange(&mut self, content: f64, viewport: f64, scale: f32) -> i64 {
        self.arrange_until((content - viewport).max(0.0), viewport, scale)
    }

    /// 同 [`Self::arrange`]，滚到头不是内容的末尾贴着边、由控件自己定的（分栏）：最多滚 `max` 远。
    pub(crate) fn arrange_until(&mut self, max: f64, viewport: f64, scale: f32) -> i64 {
        self.max_offset = max;
        self.viewport = viewport;
        self.scale = scale;
        if std::mem::take(&mut self.to_end) {
            self.offset.set_target(max);
        }
        if self.offset.target() > max || self.offset.value() > max {
            self.inertia = None;
            self.offset.jump_to(self.offset.value().min(max));
        }
        self.placed = self.look();
        self.placed.0
    }

    /// 沿着滚的方向，`rect` 从哪儿起、多长。
    fn span(&self, rect: Rect) -> (i32, i32) {
        match self.axis {
            Axis::Vertical => (rect.y, rect.height),
            Axis::Horizontal => (rect.x, rect.width),
        }
    }

    fn along(&self, x: f64, y: f64) -> f64 {
        match self.axis {
            Axis::Vertical => y,
            Axis::Horizontal => x,
        }
    }

    /// 滑块在控件里的位置（物理像素，相对控件左上角）；内容放得下就没有滑块。
    fn thumb(&self) -> Option<Rect> {
        let max = self.max_offset;
        if max <= 0.0 || self.gutter.is_empty() {
            return None;
        }
        let px = |logical: f32| (logical * self.scale).round() as i32;
        // 滑槽沿着滚的方向两头各缩进一点，滑块横过来在这一条正中。
        let (start, length) = self.span(self.gutter);
        let track = (start + px(TRACK_INSET), length - 2 * px(TRACK_INSET));
        let share = self.viewport / (self.viewport + max);
        let thumb_length = ((f64::from(track.1) * share).round() as i32)
            .max(px(THUMB_MIN_LENGTH))
            .min(track.1);
        let progress = (self.placed.0 as f64 / (max * f64::from(self.scale))).clamp(0.0, 1.0);
        let at = track.0 + (f64::from(track.1 - thumb_length) * progress).round() as i32;
        let swell = (self.placed.1 as f32 / 4096.0).max(0.0);
        // 那一条窄，滑块照着比例细。
        let slim = self.room() / GUTTER;
        let thickness =
            px(THUMB_WIDTH * slim) + (THUMB_GROWTH * slim * self.scale * swell).round() as i32;
        let gutter = self.gutter;
        Some(match self.axis {
            Axis::Vertical => Rect::new(
                gutter.x + (gutter.width - thickness) / 2,
                at,
                thickness,
                thumb_length,
            ),
            Axis::Horizontal => Rect::new(
                at,
                gutter.y + (gutter.height - thickness) / 2,
                thumb_length,
                thickness,
            ),
        })
    }

    /// 排版时调：滚动条放在 `gutter` 这一条里（物理像素，相对控件左上角），把那一条（`rail`，[`Self::thumb_element`]
    /// 给的）连同滑块更新好、摆到位。
    pub(crate) fn place_thumb<S: 'static>(
        &mut self,
        cx: &mut LayoutCx<'_, S>,
        rail: crate::tree::NodeId,
        gutter: Rect,
    ) {
        self.set_gutter(gutter);
        let thumb = self
            .thumb()
            .map(|thumb| thumb.translate(-gutter.x, -gutter.y));
        let rail = cx.update_child(rail, self.rail(thumb));
        cx.measure(
            rail,
            Constraints::tight(gutter.width as f32, gutter.height as f32),
        );
        cx.place(rail, gutter.x as f32, gutter.y as f32);
        cx.fade(rail, f32::from(self.placed.3) / 255.0);
    }

    /// `area`（窗口坐标）去掉留给滚动条的那一条：滚动区挪像素只挪内容那一块。滑槽是窗口那一块悬停底画的，
    /// 不跟着内容滚，一起挪了就花了。`bounds` 是滚动区自己的范围。
    pub(crate) fn beside_gutter(&self, area: Rect, bounds: Rect) -> Rect {
        if self.gutter.is_empty() {
            return area;
        }
        match self.axis {
            Axis::Vertical => Rect::from_edges(
                area.x,
                area.y,
                area.right().min(bounds.x + self.gutter.x),
                area.bottom(),
            ),
            Axis::Horizontal => Rect::from_edges(
                area.x,
                area.y,
                area.right(),
                area.bottom().min(bounds.y + self.gutter.y),
            ),
        }
    }

    /// 滚动条那一条和里面的滑块（`thumb` 相对那一条，没有就是内容放得下）。
    fn rail<S: 'static>(&self, thumb: Option<Rect>) -> Element<S> {
        let (_, hover, held, _) = self.placed;
        Element::with_children(
            Rail {
                axis: self.axis,
                thumb,
            },
            vec![Thumb { hover, held }.into()],
        )
    }

    /// 滚动条放在 `gutter` 这一条里（物理像素，相对控件左上角）。自己画滑块的（菜单的行是自己画的，没有子控件）
    /// 排版时直接调它，画的时候用 [`Self::drawn_thumb`]。
    pub(crate) fn set_gutter(&mut self, gutter: Rect) {
        self.gutter = gutter;
    }

    /// 自己画滑块的：滑块在哪（物理像素，相对控件左上角）、什么颜色；内容放得下就没有。
    pub(crate) fn drawn_thumb(&self, palette: &Palette) -> Option<(Rect, Color)> {
        self.thumb().map(|rect| (rect, self.thumb_ink(palette)))
    }

    /// 刚生成的滚动条那一条（重新生成描述时用）：排版时 [`Self::place_thumb`] 再按这一次摆。
    pub(crate) fn thumb_element<S: 'static>(&self) -> Element<S> {
        self.rail(None)
    }

    /// 拉框拉到边上时自动滚：直接挪 `distance`（逻辑像素），夹在内容范围里。
    pub(crate) fn shift(&mut self, distance: f64) {
        self.inertia = None;
        self.move_to((self.offset.value() + distance).clamp(0.0, self.max_offset));
    }

    /// 往 `toward` 那边（往下是正的）还有没露出来的内容：滚到头了，停在边上拖着的文件不再每帧醒来滚。
    pub(crate) fn has_room(&self, toward: f64) -> bool {
        let offset = self.offset.value();
        match toward < 0.0 {
            true => offset > 0.0,
            false => offset < self.max_offset,
        }
    }

    /// 停在最后：要去的和现在的都在头上（不在往回滚，也不在往那边滑）。内容放得下时也算。
    pub(crate) fn resting_at_end(&self) -> bool {
        let end = self.max_offset - 0.5;
        self.offset.target() >= end && self.offset.value() >= end
    }

    /// 看着的内容自己往下挪了 `distance`（逻辑像素，上面没排过的排出来比估的高）：偏移和要滚去的地方一起挪，看着的
    /// 不动，正滚着的接着滚；要滚到末尾的滚到新的末尾。
    pub(crate) fn follow(&mut self, distance: f64) {
        let heading = self.offset.target();
        self.to_end = heading > 0.0 && heading >= self.max_offset - 0.5;
        self.offset.shift(distance);
    }

    /// 换显示方式时让某一项留在原来的高度：偏移直接设到 `offset`（逻辑像素），排版时夹进内容范围。
    pub(crate) fn hold(&mut self, offset: f64) {
        self.inertia = None;
        self.offset.jump_to(offset.max(0.0));
    }

    /// 内容里 `top` 到 `bottom` 这一段看不见就直接到位（不滑过去）露出它；视口高 `viewport`。
    pub(crate) fn show(&mut self, top: f64, bottom: f64, viewport: f64) {
        let current = self.offset.target();
        if top < current {
            self.hold(top);
        } else if bottom > current + viewport {
            self.hold(bottom - viewport);
        }
    }

    /// 滚到了哪：0 是顶，1 是底（内容放得下时是 0）。
    pub(crate) fn fraction(&self) -> f64 {
        let max = self.max_offset;
        if max <= 0.0 {
            0.0
        } else {
            (self.offset.value() / max).clamp(0.0, 1.0)
        }
    }

    /// 正按着滑块在拖。
    pub(crate) fn grabbing(&self) -> bool {
        self.grab.is_some()
    }

    /// 看得见的长度（逻辑像素，上次排版量的）：翻页翻这么多。
    pub(crate) fn viewport(&self) -> f64 {
        self.viewport
    }

    /// 现在内容往上挪了多少（物理像素，取整）：和下次排版摆子控件用的一样。
    pub(crate) fn pixel_offset(&self) -> i64 {
        self.look().0
    }

    /// 现在滚到了哪（逻辑像素，没取整）。
    pub(crate) fn offset(&self) -> f64 {
        self.offset.value()
    }

    /// 正往哪滚（逻辑像素）：没在滚就是现在的地方。
    pub(crate) fn heading(&self) -> f64 {
        self.offset.target()
    }

    /// 要滚到哪 `top..bottom`（逻辑像素）才露出来：已经露着就是正往那里去的地方。比一屏还高的占满这一屏就算露着。
    pub(crate) fn revealing(&self, top: f64, bottom: f64) -> f64 {
        let (at_top, at_bottom) = (top, bottom - self.viewport);
        let shown = at_top.min(at_bottom)..=at_top.max(at_bottom);
        let wanted = self.offset.target().clamp(*shown.start(), *shown.end());
        wanted.clamp(0.0, self.max_offset)
    }

    /// 让内容里 `top..bottom`（逻辑像素）露出来：滑过去。隔了两屏以上先跳到离它一屏的地方，再滑最后这一屏
    /// （一路滑过去只会糊成一片，直接跳过去又看不出是往哪边走的）。
    pub(crate) fn reveal(&mut self, top: f64, bottom: f64) {
        let wanted = self.revealing(top, bottom);
        if wanted == self.offset.target() {
            return;
        }
        self.inertia = None;
        let distance = wanted - self.offset.value();
        if distance.abs() > 2.0 * self.viewport {
            self.offset
                .jump_to(wanted - distance.signum() * self.viewport);
        }
        self.offset.set_target(wanted);
    }

    /// 从正要去的地方再走 `distance`（逻辑像素），滑过去：滚轮一格、方向键一下。
    pub(crate) fn step(&mut self, distance: f64) {
        self.inertia = None;
        let wanted = self.offset.target() + distance;
        self.offset.set_target(wanted.clamp(0.0, self.max_offset));
    }

    /// 翻页键翻一屏（留一点上一屏的，接得上），Home、End 到头。返回是不是这几个键。
    pub(crate) fn page(&mut self, key: Key) -> bool {
        let page = self.viewport * PAGE_SHARE;
        let target = self.offset.target();
        let wanted = match key {
            Key::PageUp => target - page,
            Key::PageDown => target + page,
            Key::Home => 0.0,
            Key::End => self.max_offset,
            _ => return false,
        };
        self.inertia = None;
        self.offset.set_target(wanted.clamp(0.0, self.max_offset));
        true
    }

    /// 处理这个方向的滚轮、触控板，拖滚动条。`step` 是滚轮一格滚多远（逻辑像素）。
    pub(crate) fn event<S>(&mut self, event: &Event, cx: &mut EventCx<'_, S>, step: f64) -> Status {
        let bounds = cx.bounds();
        let gutter = self.gutter.translate(bounds.x, bounds.y);
        let status = match *event {
            // 按着 Ctrl 转滚轮是放大缩小（文档、文件区的疏密），不滚。
            Event::Scroll { axis, delta, .. }
                if axis == self.axis && self.max_offset > 0.0 && !cx.modifiers().ctrl =>
            {
                self.scroll(delta, step, cx.now());
                Status::Handled
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } if gutter.contains(x, y) && self.max_offset > 0.0 => {
                let thumb = self
                    .thumb()
                    .expect("内容放不下就有滑块")
                    .translate(bounds.x, bounds.y);
                let (start, length) = self.span(thumb);
                let at = self.along(x, y);
                let inside = (f64::from(start)..f64::from(start + length)).contains(&at);
                self.grab = Some(if inside {
                    at - f64::from(start)
                } else {
                    f64::from(length) / 2.0
                });
                self.held.set_target(1.0);
                self.drag(at, bounds);
                cx.capture_pointer();
                cx.keep_focus();
                Status::Handled
            }
            Event::PointerMoved { x, y } if self.grab.is_some() => {
                self.drag(self.along(x, y), bounds);
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                self.hover(gutter.contains(x, y));
                Status::Ignored
            }
            Event::PointerReleased { x, y, .. } if self.grab.is_some() => {
                self.grab = None;
                self.held.set_target(0.0);
                self.hover(gutter.contains(x, y));
                Status::Handled
            }
            Event::Hovered(false) if self.grab.is_none() => {
                self.hover(false);
                Status::Ignored
            }
            // 滚动条常驻的不要叫醒：那是用它滚的列表、菜单自己定的。
            Event::Wake => match &mut self.hiding {
                Some(bar) => {
                    bar.rest();
                    Status::Handled
                }
                None => Status::Ignored,
            },
            _ => Status::Ignored,
        };
        if self.look().0 != self.placed.0 {
            cx.invalidate(Change::LAYOUT);
        }
        status
    }

    /// 同 [`Self::event`]，给只有这一个方向能滚的：另一个方向转的滚轮也算它的。
    pub(crate) fn event_either_way<S>(
        &mut self,
        event: &Event,
        cx: &mut EventCx<'_, S>,
        step: f64,
    ) -> Status {
        match *event {
            Event::Scroll { x, y, delta, .. } => {
                let axis = self.axis;
                self.event(&Event::Scroll { x, y, axis, delta }, cx, step)
            }
            _ => self.event(event, cx, step),
        }
    }

    fn scroll(&mut self, delta: ScrollDelta, step: f64, now: Instant) {
        let max = self.max_offset;
        match delta {
            ScrollDelta::Steps(steps) => self.step(steps * step),
            ScrollDelta::Pixels(pixels) => {
                let distance = pixels / f64::from(self.scale);
                self.inertia = None;
                let elapsed = self
                    .last_touch
                    .map(|last| now.saturating_duration_since(last).as_secs_f64());
                self.touch_velocity = match elapsed {
                    Some(seconds) if seconds < VELOCITY_RESET_SECONDS => {
                        0.7 * (distance / seconds.max(0.004)) + 0.3 * self.touch_velocity
                    }
                    _ => 0.0,
                };
                self.last_touch = Some(now);
                self.move_to((self.offset.value() + distance).clamp(0.0, max));
            }
            ScrollDelta::Released => {
                self.inertia = Inertia::new(self.touch_velocity);
                self.touch_velocity = 0.0;
                self.last_touch = None;
            }
        }
    }

    /// 拖滑块：指针在滑槽里的位置（沿着滚的方向，窗口坐标）换成偏移。
    fn drag(&mut self, at: f64, bounds: Rect) {
        let Some(grab) = self.grab else {
            return;
        };
        let Some(thumb) = self.thumb() else {
            return;
        };
        let (start, length) = self.span(self.gutter.translate(bounds.x, bounds.y));
        let inset = f64::from((TRACK_INSET * self.scale).round());
        let travel = (f64::from(length) - 2.0 * inset - f64::from(self.span(thumb).1)).max(1.0);
        let progress = ((at - grab - f64::from(start) - inset) / travel).clamp(0.0, 1.0);
        self.inertia = None;
        self.move_to(progress * self.max_offset);
    }

    pub(crate) fn animate(&mut self, seconds: f64) -> Animation {
        match &mut self.inertia {
            Some(inertia) => match inertia.step(seconds) {
                Some(distance) => {
                    let wanted = self.offset.value() + distance;
                    let offset = wanted.clamp(0.0, self.max_offset);
                    self.move_to(offset);
                    if offset != wanted {
                        self.inertia = None;
                    }
                }
                None => self.inertia = None,
            },
            None => {
                self.moved |= !self.offset.is_settled();
                self.offset.step(seconds);
            }
        }
        self.gutter_hover.step(seconds);
        self.held.step(seconds);
        let gliding = self.inertia.is_some() || !self.offset.is_settled();
        let in_use = gliding || self.grabbing() || self.gutter_hovered();
        let wake = self
            .hiding
            .as_mut()
            .and_then(|bar| bar.step(in_use, seconds));
        Animation {
            change: Change::layout_if(&self.placed, &self.look()),
            running: gliding
                || !self.gutter_hover.is_settled()
                || !self.held.is_settled()
                || self
                    .hiding
                    .as_ref()
                    .is_some_and(|bar| !bar.shown.is_settled()),
            wake,
            ..Animation::IDLE
        }
    }
}

/// 平时藏着的滚动条：在滚、在拖、指针在那一条上时淡入，都停下 [`BAR_LINGER`] 以后淡出。
struct HidingBar {
    /// 那一条有多宽（逻辑像素）。
    room: f32,
    /// 0 → 1：看得见。
    shown: Spring,
    /// 触控板、按住滑块一下就挪到位，没有在滚的过程，单记一笔。
    nudged: bool,
    /// 定了叫醒，到时候淡出；又用起来就不算数了。
    leaving: bool,
}

impl HidingBar {
    fn new(room: f32) -> Self {
        Self {
            room,
            shown: Spring::new(0.0, GLIDE),
            nudged: false,
            leaving: false,
        }
    }

    fn alpha(&self) -> u8 {
        (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8
    }

    /// 推一帧。返回多久以后叫醒，好淡出（[`Self::rest`]）。
    fn step(&mut self, in_use: bool, seconds: f64) -> Option<Duration> {
        let nudged = std::mem::take(&mut self.nudged);
        if in_use || nudged {
            self.shown.set_target(1.0);
            self.leaving = false;
        }
        self.shown.step(seconds);
        let leaves = !in_use && !self.leaving && self.shown.target() > 0.0;
        self.leaving |= leaves;
        leaves.then_some(BAR_LINGER)
    }

    fn rest(&mut self) {
        if std::mem::take(&mut self.leaving) {
            self.shown.set_target(0.0);
        }
    }
}

/// 滚动条那一条：盖住留给滚动条的整条（物理像素的位置、大小由滚动区排版时定），指针在上面时窗口那一块悬停底铺成
/// 一条圆头的滑槽，和别的能点的控件一样从别处飞过来。自己不画，滑块是它的子控件：滚的时候只重画滑块走过的地方。
pub(crate) struct Rail {
    axis: Axis,
    /// 滑块在这一条里的位置（物理像素，相对这一条）；内容放得下就没有滑块，也不要悬停底。
    thumb: Option<Rect>,
}

impl<S: 'static> Widget<S> for Rail {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Rail = newer(newer_widget);
        let change = Change::layout_if(&self.thumb, &incoming.thumb);
        self.axis = incoming.axis;
        self.thumb = incoming.thumb;
        change
    }

    /// 只摆滑块，自己不画（滑槽是窗口那一块悬停底）。
    fn paints(&self) -> bool {
        false
    }

    /// 不跟着内容滚：滚动区挪像素时不挪它这一条（[`Scroller::beside_gutter`]）。
    fn pinned(&self) -> bool {
        true
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let thumb = self.thumb.unwrap_or_default();
        let child = cx.children()[0];
        cx.measure(
            child,
            Constraints::tight(thumb.width as f32, thumb.height as f32),
        );
        cx.place(child, thumb.x as f32, thumb.y as f32);
        constraints.min
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, _theme: &Theme) -> Option<Spot> {
        self.thumb?;
        let px = |logical: f32| (logical * scale).round() as i32;
        let (across, along) = (px(TROUGH_INSET.0), px(TROUGH_INSET.1));
        let trough = match self.axis {
            Axis::Vertical => Rect::new(
                bounds.x + across,
                bounds.y + along,
                bounds.width - 2 * across,
                bounds.height - 2 * along,
            ),
            Axis::Horizontal => Rect::new(
                bounds.x + along,
                bounds.y + across,
                bounds.width - 2 * along,
                bounds.height - 2 * across,
            ),
        };
        let radius = trough.width.min(trough.height) as f32 / 2.0 / scale;
        Some(Spot::filling(trough, radius, scale))
    }
}

/// 滚动条的滑块：按悬停、按住的深浅画一个胶囊。
pub(crate) struct Thumb {
    hover: i32,
    held: i32,
}

impl<S: 'static> Widget<S> for Thumb {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Thumb = newer(newer_widget);
        let change = Change::paint_if(
            &(self.hover.clamp(0, 4096), self.held),
            &(incoming.hover.clamp(0, 4096), incoming.held),
        );
        self.hover = incoming.hover;
        self.held = incoming.held;
        change
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let color = thumb_color(
            &cx.theme.palette,
            self.hover as f32 / 4096.0,
            self.held as f32 / 4096.0,
        );
        let radius = cx.bounds.width.min(cx.bounds.height) as f32 / 2.0;
        painter.fill_rounded_rect(cx.bounds, radius, color);
    }
}

crate::into_element!(Thumb);

/// 滑块的颜色：平常是分隔线那么淡，指针到了那一条上（`hover` 到 1）深一档，按住拖（`held` 到 1）再往字的颜色靠一半。
fn thumb_color(palette: &Palette, hover: f32, held: f32) -> Color {
    palette
        .outline
        .mix(palette.muted, hover.clamp(0.0, 1.0))
        .mix(palette.text, 0.5 * held.clamp(0.0, 1.0))
}
