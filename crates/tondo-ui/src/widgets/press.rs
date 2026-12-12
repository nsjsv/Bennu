//! 能按的控件共用的：悬停、按下的弹簧，以及几档统一的动作。

use tondo::{Spring, SpringParams};

use crate::widget::{Animation, Change};

/// 0..=1 的移动（开关圆钮、单选圆点、分段的选中块）：平滑到位，不冲过头。
pub(crate) const GLIDE: SpringParams = SpringParams {
    rest: 0.001,
    ..SpringParams::MOTION
};
/// 拖着分段控件的选中块走：紧跟指针，不回弹，只抹掉指针事件之间的小跳动。
pub(crate) const FOLLOW: SpringParams = SpringParams {
    stiffness: 1600.0,
    damping_ratio: 1.0,
    rest: 0.001,
};
/// 滑块点到别处时值滑过去：跟手、不回弹。
pub(crate) const SLIDE: SpringParams = SpringParams {
    stiffness: 420.0,
    damping_ratio: 1.0,
    rest: 0.0005,
};

/// 按下、松开：按下要快，松开平滑回去，不回弹。
const PRESS: SpringParams = SpringParams {
    stiffness: 2500.0,
    damping_ratio: 1.0,
    rest: 0.001,
};
/// 按下那一刻给的初速度（每秒按下深度）：60Hz 下两帧就按下去大半。
const PRESS_KICK: f64 = 16.0;
/// 按到底时缩到原来的多少。
const PRESSED_SCALE: f32 = 0.955;
/// 松手时按下动画至少要走到这么深才弹回：点得再快也看得到按下去了。
const VISIBLE_PRESS: f64 = 0.7;
/// 按下、悬停的弹簧，以及画的时候用的那份取整后的样子。
pub(crate) struct Pressable {
    hover: Spring,
    press: Spring,
    release_pending: bool,
    /// 上次画的样子：悬停 0..=255、按下深度 ×4096。画的时候只用它。
    look: (u8, i32),
}

impl Pressable {
    pub(crate) fn new() -> Self {
        Self {
            hover: Spring::new(0.0, SpringParams::FADE),
            press: Spring::new(0.0, PRESS),
            release_pending: false,
            look: (0, 0),
        }
    }

    pub(crate) fn hover(&mut self, inside: bool) {
        self.hover.set_target(f64::from(u8::from(inside)));
    }

    pub(crate) fn press(&mut self) {
        self.release_pending = false;
        self.press.set_target(1.0);
        self.press.push(PRESS_KICK);
    }

    /// 松开。返回之前按着没有：在别处按下、拖过来松手的不算点了这个控件。
    pub(crate) fn release(&mut self) -> bool {
        if self.press.target() == 0.0 {
            return false;
        }
        if self.press.value() >= VISIBLE_PRESS {
            self.press.set_target(0.0);
        } else {
            self.release_pending = true;
        }
        true
    }

    pub(crate) fn animate(&mut self, seconds: f64) -> Animation {
        self.hover.step(seconds);
        self.press.step(seconds);
        if self.release_pending && self.press.value() >= VISIBLE_PRESS {
            self.release_pending = false;
            self.press.set_target(0.0);
        }
        let look = (
            (self.hover.value().clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.press.value() * 4096.0).round() as i32,
        );
        let change = Change::paint_if(&self.look, &look);
        self.look = look;
        Animation {
            change,
            running: self.release_pending || !self.hover.is_settled() || !self.press.is_settled(),
            ..Animation::IDLE
        }
    }

    pub(crate) fn hover_amount(&self) -> f32 {
        f32::from(self.look.0) / 255.0
    }

    pub(crate) fn press_amount(&self) -> f32 {
        (self.look.1 as f32 / 4096.0).clamp(0.0, 1.0)
    }

    /// 绕中心缩放的倍数。
    pub(crate) fn scale(&self) -> f32 {
        1.0 - (1.0 - PRESSED_SCALE) * self.look.1 as f32 / 4096.0
    }
}

/// 0..=1 附近的动画值落到 1/4096：画面上分得出的精度，变了才重画。
pub(crate) fn quantize(value: f64) -> i32 {
    (value * 4096.0).round() as i32
}
