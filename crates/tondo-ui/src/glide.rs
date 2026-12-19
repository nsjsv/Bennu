//! 自己算位置的滚动（按需读的大文档：位置是「顶上那一行 + 行里滚过的像素」，没有整篇多长）用的手感：和
//! [`crate::scroll`] 一样的滚轮平滑滚、触控板跟手、松手惯性，只是交出来的是每一帧该走多远，走不动了（到头、
//! 后面的还没读进来）告诉它停。
//!
//! 用法：事件里 [`Glide::wheel`]，动画里 [`Glide::step`] 拿到这一帧的距离去滚；滚的比要的少就 [`Glide::stop`]。

use std::time::Instant;

use tondo::{Inertia, ScrollDelta, Spring, SpringParams};

/// 滚轮一格滚多远（逻辑像素），和滚动区一样。
pub const WHEEL_STEP: f64 = 60.0;
/// 触控板两次滑动隔得比这久，就不算同一次滑动，速度从头算。
const VELOCITY_RESET_SECONDS: f64 = 0.1;

/// 一个方向上的滚动手感。距离都按逻辑像素算，往下（往右）是正的。
pub struct Glide {
    /// 滚轮要走的总路程：值是走到哪了，目标是该走到哪。
    travel: Spring,
    /// 上一帧走到的地方（交出去的是两帧之差）。
    reported: f64,
    inertia: Option<Inertia>,
    touch_velocity: f64,
    last_touch: Option<Instant>,
    /// 触控板跟手的、还没交出去的那一截。
    touched: f64,
}

impl Default for Glide {
    fn default() -> Self {
        Self {
            travel: Spring::new(0.0, SpringParams::SCROLL),
            reported: 0.0,
            inertia: None,
            touch_velocity: 0.0,
            last_touch: None,
            touched: 0.0,
        }
    }
}

impl Glide {
    /// 滚了一下（`step` 是滚轮一格多远，逻辑像素）：滚轮的平滑地走过去，触控板的跟着手指，松手按惯性滑。
    pub fn wheel(&mut self, delta: ScrollDelta, step: f64, scale: f32, now: Instant) {
        match delta {
            ScrollDelta::Steps(steps) => {
                self.inertia = None;
                self.travel.set_target(self.travel.target() + steps * step);
            }
            ScrollDelta::Pixels(pixels) => {
                let distance = pixels / f64::from(scale);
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
                self.touched += distance;
            }
            ScrollDelta::Released => {
                self.inertia = Inertia::new(self.touch_velocity);
                self.touch_velocity = 0.0;
                self.last_touch = None;
            }
        }
    }

    /// 推进 `seconds`，交出这一帧该滚多远。
    pub fn step(&mut self, seconds: f64) -> f64 {
        let mut distance = std::mem::take(&mut self.touched);
        if let Some(inertia) = &mut self.inertia {
            match inertia.step(seconds) {
                Some(moved) => distance += moved,
                None => self.inertia = None,
            }
        }
        self.travel.step(seconds);
        distance += self.travel.value() - self.reported;
        self.reported = self.travel.value();
        distance
    }

    /// 滚不动了：没走完的路不走了。
    pub fn stop(&mut self) {
        self.travel.jump_to(self.travel.value());
        self.reported = self.travel.value();
        self.inertia = None;
        self.touched = 0.0;
    }

    /// 还在走（下一帧还要推）。
    pub fn moving(&self) -> bool {
        !self.travel.is_settled() || self.inertia.is_some() || self.touched != 0.0
    }
}

#[cfg(test)]
#[path = "glide_tests.rs"]
mod tests;
