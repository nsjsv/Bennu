//! 滚动区和列表共用的滚动：滚轮平滑滚、触控板跟手加松手惯性、拖滚动条，以及滚动条滑块。

use std::time::Instant;

use tondo::{Inertia, Painter, PointerButton, Rect, ScrollDelta, Spring, SpringParams};

use crate::units::{Constraints, Extent};
use crate::widget::{newer, Animation, Change, Event, EventCx, LayoutCx, PaintCx, Status, Widget};

/// 右边留给滚动条的一条有多宽（逻辑像素）。内容不伸进去，滑块不盖字。
pub(crate) const GUTTER: f32 = 14.0;
/// 滑槽上下各缩进多少，滑块不贴着滚动区的边。
const TRACK_INSET: f32 = 4.0;
const THUMB_WIDTH: f32 = 6.0;
/// 指针移到滚动条那一条上时滑块加宽多少，好拖。
const THUMB_GROWTH: f32 = 4.0;
const THUMB_MIN_LENGTH: f32 = 36.0;
/// 触控板两次滑动隔得比这久，就不算同一次滑动，速度从头算。
const VELOCITY_RESET_SECONDS: f64 = 0.1;

/// 滚动的状态。偏移按逻辑像素记：缩放变了，看到的还是同一块内容。
pub(crate) struct Scroller {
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
    /// 上次排版用的偏移（物理像素，取整）和滑块的样子：动画只在它们变了时才要重排。
    placed: (i64, u8),
}

impl Scroller {
    pub(crate) fn new() -> Self {
        Self {
            offset: Spring::new(0.0, SpringParams::SCROLL),
            inertia: None,
            touch_velocity: 0.0,
            last_touch: None,
            gutter_hover: Spring::new(0.0, SpringParams::FADE),
            grab: None,
            content: 0.0,
            viewport: 0.0,
            scale: 1.0,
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

    /// 滑块在控件里的位置（物理像素，相对控件左上角）；内容放得下就没有滑块。
    fn thumb(&self, size: Extent) -> Option<Rect> {
        let max = self.max_offset();
        if max <= 0.0 {
            return None;
        }
        let px = |logical: f32| (logical * self.scale).round() as i32;
        let gutter = px(GUTTER);
        let (width, height) = (size.width.round() as i32, size.height.round() as i32);
        let track = Rect::from_edges(
            width - gutter,
            px(TRACK_INSET),
            width,
            height - px(TRACK_INSET),
        );
        let share = self.viewport / self.content;
        let length = ((f64::from(track.height) * share).round() as i32)
            .max(px(THUMB_MIN_LENGTH))
            .min(track.height);
        let progress = (self.placed.0 as f64 / (max * f64::from(self.scale))).clamp(0.0, 1.0);
        let y = track.y + (f64::from(track.height - length) * progress).round() as i32;
        let thickness = px(THUMB_WIDTH)
            + (THUMB_GROWTH * self.scale * f32::from(self.placed.1) / 255.0).round() as i32;
        Some(Rect::new(
            track.x + (track.width - thickness) / 2,
            y,
            thickness,
            length,
        ))
    }

    /// 排版时调：把滑块（`thumb`，最后一个子控件）的样子更新好、摆到位。
    pub(crate) fn place_thumb<S: 'static>(
        &self,
        cx: &mut LayoutCx<'_, S>,
        thumb: crate::tree::NodeId,
        size: Extent,
    ) {
        let rect = self.thumb(size).unwrap_or_default();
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

    /// 刚生成的滑块描述，样子和现在的一样（重新生成描述时用）。
    pub(crate) fn thumb_element<S: 'static>(&self) -> crate::Element<S> {
        Thumb {
            hover: self.placed.1,
        }
        .into()
    }

    /// 让内容里 `top..bottom`（逻辑像素）露出来：离得近滑过去，隔了两屏以上直接跳（一路滑过去
    /// 只会糊成一片）。返回跳了没有。
    pub(crate) fn reveal(&mut self, top: f64, bottom: f64) -> bool {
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
            return false;
        }
        self.inertia = None;
        let far = (wanted - self.offset.value()).abs() > 2.0 * self.viewport;
        if far {
            self.offset.jump_to(wanted);
        } else {
            self.offset.set_target(wanted);
        }
        far
    }

    /// 处理滚轮、触控板、拖滚动条。`step` 是滚轮一格滚多远（逻辑像素）。
    pub(crate) fn event<S>(&mut self, event: &Event, cx: &mut EventCx<'_, S>, step: f64) -> Status {
        let bounds = cx.bounds();
        let gutter = Rect::from_edges(
            bounds.right() - (GUTTER * self.scale).round() as i32,
            bounds.y,
            bounds.right(),
            bounds.bottom(),
        );
        let status = match *event {
            Event::Scroll { delta, .. } if self.max_offset() > 0.0 => {
                self.scroll(delta, step, cx.now());
                Status::Handled
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } if gutter.contains(x, y) && self.max_offset() > 0.0 => {
                let size = Extent::new(bounds.width as f32, bounds.height as f32);
                let thumb = self
                    .thumb(size)
                    .expect("内容放不下就有滑块")
                    .translate(bounds.x, bounds.y);
                let inside = (f64::from(thumb.y)..f64::from(thumb.bottom())).contains(&y);
                self.grab = Some(if inside {
                    y - f64::from(thumb.y)
                } else {
                    f64::from(thumb.height) / 2.0
                });
                self.drag(y, bounds);
                cx.capture_pointer();
                Status::Handled
            }
            Event::PointerMoved { y, .. } if self.grab.is_some() => {
                self.drag(y, bounds);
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

    /// 拖滑块：指针在滑槽里的位置换成偏移。
    fn drag(&mut self, y: f64, bounds: Rect) {
        let Some(grab) = self.grab else {
            return;
        };
        let size = Extent::new(bounds.width as f32, bounds.height as f32);
        let Some(thumb) = self.thumb(size) else {
            return;
        };
        let inset = f64::from((TRACK_INSET * self.scale).round());
        let travel = (f64::from(bounds.height) - 2.0 * inset - f64::from(thumb.height)).max(1.0);
        let progress = ((y - grab - f64::from(bounds.y) - inset) / travel).clamp(0.0, 1.0);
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
        let palette = &cx.theme.palette;
        let color = palette
            .outline
            .mix(palette.muted, f32::from(self.hover) / 255.0);
        painter.fill_rounded_rect(cx.bounds, cx.bounds.width as f32 / 2.0, color);
    }
}

crate::into_element!(Thumb);
