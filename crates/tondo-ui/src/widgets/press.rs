//! 能按的控件共用的：悬停、按下的弹簧，以及几档统一的动作。

use std::time::Instant;

use tondo::{PointerShape, Rect, Spring, SpringParams};

use crate::widget::{Animation, Change, EventCx};

/// 0..=1 的过渡（开关变色、通知收起）：平滑到位，不冲过头。要弹一下的（打勾、点选、通知升起、
/// 动来动去的圆钮和选中块）走 [`super::jelly`]。
pub(crate) const GLIDE: SpringParams = SpringParams {
    rest: 0.001,
    ..SpringParams::MOTION
};

/// 按下：要快，不回弹。
const PRESS: SpringParams = SpringParams {
    stiffness: 2500.0,
    damping_ratio: 1.0,
    rest: 0.001,
};
/// 松开：像果冻一样弹开，冲过原大约按下深度的四分之一，再缩回去一点停住（阻尼比是
/// `SpringParams::overshooting(750.0, 0.25, _)` 算出来的，测试里核对）。
pub(crate) const RELEASE: SpringParams = SpringParams {
    stiffness: 750.0,
    damping_ratio: 0.5438,
    rest: 0.001,
};
/// 按到底时整体缩到原来的多少；弹开时冲过原大约 1.5%。
const PRESSED_SCALE: f32 = 0.94;
/// 弹开冲过原大时最多大出去多少（逻辑像素）。用 [`Pressable::scale`] 画的控件要把它算进 `reach`：
/// 控件只能画在自己的范围加 `reach` 里，大出去的部分会被裁平、圆角缺一块。
pub(crate) const PRESS_REACH: f32 = 4.0;
/// 松手时按下动画至少要走到这么深才弹回：点得再快也看得到按下去了。
const VISIBLE_PRESS: f64 = 0.7;
/// 能点的说一声能点（什么形状照 [`crate::Theme::clickable_pointer`]），点不了的是普通箭头。
pub(crate) fn hand(clickable: bool) -> PointerShape {
    match clickable {
        true => PointerShape::Pointer,
        false => PointerShape::Default,
    }
}

/// 按下、悬停的弹簧，以及画的时候用的那份取整后的样子。键盘焦点显着时和悬停一样亮（浮层里的控件靠它显焦点）。
pub(crate) struct Pressable {
    hover: Spring,
    hovered: bool,
    focus_shown: bool,
    press: Spring,
    release_pending: bool,
    /// 上次画的样子：悬停 0..=255、按下深度 ×4096。画的时候只用它。
    look: (u8, i32),
}

impl Pressable {
    pub(crate) fn new() -> Self {
        Self {
            hover: Spring::new(0.0, SpringParams::FADE),
            hovered: false,
            focus_shown: false,
            press: Spring::new(0.0, PRESS),
            release_pending: false,
            look: (0, 0),
        }
    }

    pub(crate) fn hover(&mut self, inside: bool) {
        self.hovered = inside;
        self.light_up();
    }

    pub(crate) fn show_focus(&mut self, shown: bool) {
        self.focus_shown = shown;
        self.light_up();
    }

    fn light_up(&mut self) {
        let lit = self.hovered || self.focus_shown;
        self.hover.set_target(f64::from(u8::from(lit)));
    }

    /// 键盘、读屏软件按了一下：按下去再弹回来，和点一下一样看得见。
    pub(crate) fn tap(&mut self) {
        self.press();
        self.release();
    }

    pub(crate) fn press(&mut self) {
        self.release_pending = false;
        self.press.retune(PRESS);
        self.press.set_target(1.0);
    }

    /// 松开。返回之前按着没有：在别处按下、拖过来松手的不算点了这个控件。
    pub(crate) fn release(&mut self) -> bool {
        if self.press.target() == 0.0 {
            return false;
        }
        if self.press.value() >= VISIBLE_PRESS {
            self.spring_back();
        } else {
            self.release_pending = true;
        }
        true
    }

    fn spring_back(&mut self) {
        self.press.retune(RELEASE);
        self.press.set_target(0.0);
    }

    pub(crate) fn animate(&mut self, seconds: f64) -> Animation {
        self.hover.step(seconds);
        self.press.step(seconds);
        if self.release_pending && self.press.value() >= VISIBLE_PRESS {
            self.release_pending = false;
            self.spring_back();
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

    /// 画在 `bounds` 上（`px` 是每逻辑像素几个物理像素）时绕中心缩放的倍数：按下整体缩小，松手弹开、
    /// 冲过原大一点再落回。冲过原大的部分封顶在 [`PRESS_REACH`] 以内：一整行宽的按钮按比例冲过头会
    /// 大出去一大截。
    pub(crate) fn scale(&self, bounds: Rect, px: f32) -> f32 {
        let depth = self.look.1 as f32 / 4096.0;
        let room = 2.0 * PRESS_REACH * px / bounds.width.max(bounds.height).max(1) as f32;
        (1.0 - (1.0 - PRESSED_SCALE) * depth).min(1.0 + room)
    }
}

/// 0..=1 附近的动画值落到 1/4096：画面上分得出的精度，变了才重画。
pub(crate) fn quantize(value: f64) -> i32 {
    (value * 4096.0).round() as i32
}

/// 两下之间离得比这近（物理像素）才算连着点；隔多久照系统设置（[`EventCx::double_click`]）。
const MULTI_CLICK_DISTANCE: f64 = 6.0;

/// 连着点了几下（双击选词、三击选一行）：离上一下够近、够快就算连着，数到三再从一开始。
#[derive(Default)]
pub(crate) struct Clicks {
    last: Option<(Instant, f64, f64)>,
    count: u8,
}

impl Clicks {
    pub(crate) fn press<S>(&mut self, cx: &EventCx<'_, S>, x: f64, y: f64) -> u8 {
        let now = cx.now();
        let chained = self.last.is_some_and(|(at, last_x, last_y)| {
            now.saturating_duration_since(at) <= cx.double_click()
                && (x - last_x).abs() <= MULTI_CLICK_DISTANCE
                && (y - last_y).abs() <= MULTI_CLICK_DISTANCE
        });
        self.count = if chained { self.count % 3 + 1 } else { 1 };
        self.last = Some((now, x, y));
        self.count
    }
}

/// 按下以后拖着选：单击是一个字一个字地扩，双击按词、三击按行扩，按下时选的那个词、那一行一直选着（往前拖时
/// 它的末尾是不动的那头，往后拖时开头是）。
#[derive(Clone, Debug, Default)]
pub(crate) struct Stretch {
    origin: std::ops::Range<usize>,
    unit: Unit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Unit {
    #[default]
    Grapheme,
    Word,
    Line,
}

/// 按词、按行扩选时问的：第几个字节所在的词、所在的行（一段字；编辑器里是原文位置）。
pub(crate) trait Units {
    fn word_at(&self, byte: usize) -> std::ops::Range<usize>;
    fn line_at(&self, byte: usize) -> std::ops::Range<usize>;
}

impl Units for tondo::Paragraph {
    fn word_at(&self, byte: usize) -> std::ops::Range<usize> {
        tondo::Paragraph::word_at(self, byte)
    }

    fn line_at(&self, byte: usize) -> std::ops::Range<usize> {
        tondo::Paragraph::line_at(self, byte)
    }
}

impl Stretch {
    /// 连着点了 `clicks` 下（[`Clicks::press`]），按在 `byte`：先选中的那一段。
    pub(crate) fn press(clicks: u8, byte: usize, units: &impl Units) -> Self {
        let (unit, origin) = match clicks {
            1 => (Unit::Grapheme, byte..byte),
            2 => (Unit::Word, units.word_at(byte)),
            _ => (Unit::Line, units.line_at(byte)),
        };
        Self { origin, unit }
    }

    /// 先选中的那一段。
    pub(crate) fn origin(&self) -> std::ops::Range<usize> {
        self.origin.clone()
    }

    /// 拖到 `byte`：选中的两头（不动的那头，光标那头）。
    pub(crate) fn to(&self, byte: usize, units: &impl Units) -> (usize, usize) {
        let reached = match self.unit {
            Unit::Grapheme => byte..byte,
            Unit::Word => units.word_at(byte),
            Unit::Line => units.line_at(byte),
        };
        if reached.start < self.origin.start {
            (self.origin.end, reached.start)
        } else {
            (self.origin.start, reached.end.max(self.origin.end))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_pops_back_past_full_size_within_its_reach_and_settles_exactly() {
        let small = Rect::new(0, 0, 100, 32);
        let wide = Rect::new(0, 0, 2000, 32);
        let mut pressable = Pressable::new();
        pressable.press();
        for _ in 0..20 {
            pressable.animate(1.0 / 120.0);
        }
        let pressed = pressable.scale(small, 1.0);
        assert!(pressed < 0.95, "按下去整体缩小：{pressed}");
        assert!(pressable.release());
        let (mut biggest, mut smaller_again, mut widest): (f32, f32, f32) = (0.0, 1.0, 0.0);
        for _ in 0..240 {
            pressable.animate(1.0 / 120.0);
            let scale = pressable.scale(small, 1.0);
            biggest = biggest.max(scale);
            if biggest > 1.01 {
                smaller_again = smaller_again.min(scale);
            }
            widest = widest.max(pressable.scale(wide, 1.0));
        }
        assert!(biggest > 1.01 && biggest < 1.02, "弹开冲过原大：{biggest}");
        // 全速弹开、冲过头的量不变时阻尼大一些，回缩只有冲过头的约一半。
        assert!(smaller_again < 0.999, "再缩回去一点：{smaller_again}");
        assert!(
            (widest - 1.0) * 2000.0 / 2.0 <= PRESS_REACH + 0.01,
            "长条的冲过头不出自己的 reach：{widest}"
        );
        assert_eq!(pressable.scale(small, 1.0), 1.0);
        assert!(!pressable.animate(1.0 / 120.0).running);
    }
}
