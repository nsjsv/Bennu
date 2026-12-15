//! 滚动区和列表共用的滚动：滚轮平滑滚、触控板跟手加松手惯性、拖滚动条，以及滚动条滑块。
//! 一个方向一份，横竖都能滚的（详细列表）各一份。

use std::time::Instant;

use tondo::{
    Axis, Color, Inertia, Key, Painter, PointerButton, Rect, ScrollDelta, Spring, SpringParams,
};

use crate::theme::Palette;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Status, Widget};

/// 留给滚动条的一条有多宽（逻辑像素，竖着滚的在右边，横着滚的在下边）。内容不伸进去，滑块不盖字。
pub(crate) const GUTTER: f32 = 14.0;
/// 滑槽上下各缩进多少，滑块不贴着滚动区的边。
const TRACK_INSET: f32 = 4.0;
const THUMB_WIDTH: f32 = 6.0;
/// 指针移到滚动条那一条上时滑块加宽多少，好拖。
const THUMB_GROWTH: f32 = 4.0;
const THUMB_MIN_LENGTH: f32 = 36.0;
/// 翻一页翻看得见的长度的这么多：留一截上一屏的，读着接得上。
const PAGE_SHARE: f64 = 0.9;
/// 触控板两次滑动隔得比这久，就不算同一次滑动，速度从头算。
const VELOCITY_RESET_SECONDS: f64 = 0.1;

/// 一个方向上滚动的状态。偏移按逻辑像素记：缩放变了，看到的还是同一块内容。
pub(crate) struct Scroller {
    axis: Axis,
    offset: Spring,
    inertia: Option<Inertia>,
    touch_velocity: f64,
    last_touch: Option<Instant>,
    gutter_hover: Spring,
    /// 正在拖滑块：按下的地方离滑块顶多远（物理像素）。
    grab: Option<f64>,
    /// 上次排版量出的内容总长和看得见的长度（逻辑像素）。
    content: f64,
    viewport: f64,
    scale: f32,
    /// 上次排版给滚动条的那一条（物理像素，相对控件左上角）。
    gutter: Rect,
    /// 上次排版用的偏移（物理像素，取整）和滑块的样子：动画只在它们变了时才要重排。
    placed: (i64, u8),
}

impl Scroller {
    pub(crate) fn new(axis: Axis) -> Self {
        Self {
            axis,
            offset: Spring::new(0.0, SpringParams::SCROLL),
            inertia: None,
            touch_velocity: 0.0,
            last_touch: None,
            gutter_hover: Spring::new(0.0, SpringParams::FADE),
            grab: None,
            content: 0.0,
            viewport: 0.0,
            scale: 1.0,
            gutter: Rect::default(),
            placed: (0, 0),
        }
    }

    pub(crate) fn scale(&self) -> f32 {
        self.scale
    }

    fn max_offset(&self) -> f64 {
        (self.content - self.viewport).max(0.0)
    }

    fn look(&self) -> (i64, u8) {
        let offset = (self.offset.value() * f64::from(self.scale)).round() as i64;
        let hover = (self.gutter_hover.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        (offset, hover)
    }

    /// 排版时调：记下内容和看得见的长度（逻辑像素），内容变短了把偏移夹回来。返回内容往上
    /// 挪多少（物理像素，整数：子控件整体挪整数个像素，框架才能直接挪像素）。
    pub(crate) fn arrange(&mut self, content: f64, viewport: f64, scale: f32) -> i64 {
        self.content = content;
        self.viewport = viewport;
        self.scale = scale;
        let max = self.max_offset();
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
        let max = self.max_offset();
        if max <= 0.0 || self.gutter.is_empty() {
            return None;
        }
        let px = |logical: f32| (logical * self.scale).round() as i32;
        // 滑槽沿着滚的方向两头各缩进一点，滑块横过来在这一条正中。
        let (start, length) = self.span(self.gutter);
        let track = (start + px(TRACK_INSET), length - 2 * px(TRACK_INSET));
        let share = self.viewport / self.content;
        let thumb_length = ((f64::from(track.1) * share).round() as i32)
            .max(px(THUMB_MIN_LENGTH))
            .min(track.1);
        let progress = (self.placed.0 as f64 / (max * f64::from(self.scale))).clamp(0.0, 1.0);
        let at = track.0 + (f64::from(track.1 - thumb_length) * progress).round() as i32;
        let thickness = px(THUMB_WIDTH)
            + (THUMB_GROWTH * self.scale * f32::from(self.placed.1) / 255.0).round() as i32;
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

    /// 排版时调：滚动条放在 `gutter` 这一条里（物理像素，相对控件左上角），把滑块（`thumb`）的
    /// 样子更新好、摆到位。
    pub(crate) fn place_thumb<S: 'static>(
        &mut self,
        cx: &mut LayoutCx<'_, S>,
        thumb: crate::tree::NodeId,
        gutter: Rect,
    ) {
        self.set_gutter(gutter);
        let rect = self.thumb().unwrap_or_default();
        cx.update_child(
            thumb,
            Thumb {
                hover: self.placed.1,
            }
            .into(),
        );
        cx.measure(
            thumb,
            Constraints::tight(rect.width as f32, rect.height as f32),
        );
        cx.place(thumb, rect.x as f32, rect.y as f32);
    }

    /// 滚动条放在 `gutter` 这一条里（物理像素，相对控件左上角）。自己画滑块的（菜单的行是自己画的，没有子控件）
    /// 排版时直接调它，画的时候用 [`Self::drawn_thumb`]。
    pub(crate) fn set_gutter(&mut self, gutter: Rect) {
        self.gutter = gutter;
    }

    /// 自己画滑块的：滑块在哪（物理像素，相对控件左上角）、什么颜色；内容放得下就没有。
    pub(crate) fn drawn_thumb(&self, palette: &Palette) -> Option<(Rect, Color)> {
        self.thumb()
            .map(|rect| (rect, thumb_color(palette, self.placed.1)))
    }

    /// 刚生成的滑块描述，样子和现在的一样（重新生成描述时用）。
    pub(crate) fn thumb_element<S: 'static>(&self) -> crate::Element<S> {
        Thumb {
            hover: self.placed.1,
        }
        .into()
    }

    /// 拉框拉到边上时自动滚：直接挪 `distance`（逻辑像素），夹在内容范围里。
    pub(crate) fn shift(&mut self, distance: f64) {
        self.inertia = None;
        let next = (self.offset.value() + distance).clamp(0.0, self.max_offset());
        self.offset.jump_to(next);
    }

    /// 换显示方式时让某一项留在原来的高度：偏移直接设到 `offset`（逻辑像素），排版时夹进内容范围。
    pub(crate) fn hold(&mut self, offset: f64) {
        self.inertia = None;
        self.offset.jump_to(offset.max(0.0));
    }

    /// 看得见的长度（逻辑像素，上次排版量的）：翻页翻这么多。
    pub(crate) fn viewport(&self) -> f64 {
        self.viewport
    }

    /// 现在内容往上挪了多少（物理像素，取整）：和下次排版摆子控件用的一样。
    pub(crate) fn pixel_offset(&self) -> i64 {
        self.look().0
    }

    /// 让内容里 `top..bottom`（逻辑像素）露出来：滑过去。隔了两屏以上先跳到离它一屏的地方，再滑最后这一屏
    /// （一路滑过去只会糊成一片，直接跳过去又看不出是往哪边走的）。
    pub(crate) fn reveal(&mut self, top: f64, bottom: f64) {
        let current = self.offset.target();
        let wanted = if top < current {
            top
        } else if bottom > current + self.viewport {
            bottom - self.viewport
        } else {
            current
        }
        .clamp(0.0, self.max_offset());
        if wanted == current {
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

    /// 翻页键翻一屏（留一点上一屏的，接得上），Home、End 到头。返回是不是这几个键。
    pub(crate) fn page(&mut self, key: Key) -> bool {
        let page = self.viewport * PAGE_SHARE;
        let target = self.offset.target();
        let wanted = match key {
            Key::PageUp => target - page,
            Key::PageDown => target + page,
            Key::Home => 0.0,
            Key::End => self.max_offset(),
            _ => return false,
        };
        self.inertia = None;
        self.offset.set_target(wanted.clamp(0.0, self.max_offset()));
        true
    }

    /// 处理这个方向的滚轮、触控板，拖滚动条。`step` 是滚轮一格滚多远（逻辑像素）。
    pub(crate) fn event<S>(&mut self, event: &Event, cx: &mut EventCx<'_, S>, step: f64) -> Status {
        let bounds = cx.bounds();
        let gutter = self.gutter.translate(bounds.x, bounds.y);
        let status = match *event {
            Event::Scroll { axis, delta, .. } if axis == self.axis && self.max_offset() > 0.0 => {
                self.scroll(delta, step, cx.now());
                Status::Handled
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } if gutter.contains(x, y) && self.max_offset() > 0.0 => {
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
                self.gutter_hover
                    .set_target(f64::from(u8::from(gutter.contains(x, y))));
                Status::Ignored
            }
            Event::PointerReleased { x, y, .. } if self.grab.is_some() => {
                self.grab = None;
                self.gutter_hover
                    .set_target(f64::from(u8::from(gutter.contains(x, y))));
                Status::Handled
            }
            Event::Hovered(false) if self.grab.is_none() => {
                self.gutter_hover.set_target(0.0);
                Status::Ignored
            }
            _ => Status::Ignored,
        };
        if self.look().0 != self.placed.0 {
            cx.invalidate(Change::LAYOUT);
        }
        status
    }

    fn scroll(&mut self, delta: ScrollDelta, step: f64, now: Instant) {
        let max = self.max_offset();
        match delta {
            ScrollDelta::Steps(steps) => {
                self.inertia = None;
                self.offset
                    .set_target((self.offset.target() + steps * step).clamp(0.0, max));
            }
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
                self.offset
                    .jump_to((self.offset.value() + distance).clamp(0.0, max));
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
        self.offset.jump_to(progress * self.max_offset());
    }

    pub(crate) fn animate(&mut self, seconds: f64) -> Animation {
        match &mut self.inertia {
            Some(inertia) => match inertia.step(seconds) {
                Some(distance) => {
                    let wanted = self.offset.value() + distance;
                    let offset = wanted.clamp(0.0, self.max_offset());
                    self.offset.jump_to(offset);
                    if offset != wanted {
                        self.inertia = None;
                    }
                }
                None => self.inertia = None,
            },
            None => self.offset.step(seconds),
        }
        self.gutter_hover.step(seconds);
        Animation {
            change: Change::layout_if(&self.placed, &self.look()),
            running: self.inertia.is_some()
                || !self.offset.is_settled()
                || !self.gutter_hover.is_settled(),
            ..Animation::IDLE
        }
    }
}

/// 滚动条的滑块。位置、粗细由滚动区排版时定，自己只按悬停深浅画一个胶囊。
struct Thumb {
    hover: u8,
}

impl<S: 'static> Widget<S> for Thumb {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Thumb = newer(newer_widget);
        let change = Change::paint_if(&self.hover, &incoming.hover);
        self.hover = incoming.hover;
        change
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let color = thumb_color(&cx.theme.palette, self.hover);
        painter.fill_rounded_rect(cx.bounds, cx.bounds.width as f32 / 2.0, color);
    }
}

crate::into_element!(Thumb);

/// 滑块的颜色：指针移到滚动条上时（`hover` 到 255）深一点。
fn thumb_color(palette: &Palette, hover: u8) -> Color {
    palette.outline.mix(palette.muted, f32::from(hover) / 255.0)
}
