//! 环形进度：文件操作走到哪画成圆环上的一段，进度变了顺着滑过去；不知道进度时一段弧一边转一边
//! 伸缩。转圈不会自己停，只在看得见时转（[`Animation::ambient`]），滚出去、被裁掉了不要帧。

use std::f32::consts::{FRAC_PI_2, TAU};

use tondo::{Painter, Spring, SpringParams};

use super::press::quantize;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{newer, AccessCx, Animation, Change, LayoutCx, PaintCx, Widget};

/// 默认多大（逻辑像素），线宽占直径的几分之一。
const SIZE: f32 = 20.0;
const THICKNESS: f32 = 1.0 / 8.0;
/// 转圈：转一圈多久、弧伸缩一次多久（秒），弧最短、最长占一圈的几成。
const TURN: f64 = 1.1;
const BREATH: f64 = 1.7;
const SHORTEST: f64 = 0.12;
const LONGEST: f64 = 0.62;

pub struct ProgressRing {
    fraction: Option<f64>,
    size: f32,
    /// 画出来的进度：变了顺着滑过去。
    shown: Spring,
    /// 转圈转了多久（秒，只在看得见时走）。
    spun: f64,
    /// 画出来的样子：进度时是（进度, 0），转圈时是（转到哪, 弧多长），都按 4096 一圈取整；最后是多浓。
    painted: (i32, i32, i32),
    /// 应用说完事了（[`ProgressRing::done`]）；淡到几成。
    done: bool,
    opacity: Spring,
}

/// 环形进度：`Some(0.4)` 画到四成，`None` 是不知道进度、转圈。
pub fn progress_ring(fraction: Option<f64>) -> ProgressRing {
    let shown = fraction.unwrap_or(0.0).clamp(0.0, 1.0);
    let mut ring = ProgressRing {
        fraction: fraction.map(|fraction| fraction.clamp(0.0, 1.0)),
        size: SIZE,
        shown: Spring::new(shown, SpringParams::FADE),
        spun: 0.0,
        painted: (0, 0, 0),
        done: false,
        opacity: Spring::new(1.0, SpringParams::FADE),
    };
    ring.painted = ring.look();
    ring
}

impl ProgressRing {
    /// 直径（逻辑像素）。
    pub fn size(mut self, logical: f32) -> Self {
        self.size = logical;
        self
    }

    /// 完事了：走满、淡掉，之后占着位置什么都不画，读屏也不念。完事后还要接着描述它，不然来不及淡就没了；
    /// 头一次描述就完事了的不出现。
    pub fn done(mut self) -> Self {
        self.done = true;
        self.opacity = Spring::new(0.0, SpringParams::FADE);
        self.painted = self.look();
        self
    }

    fn look(&self) -> (i32, i32, i32) {
        let (start, sweep) = match self.fraction {
            Some(_) => (quantize(self.shown.value()), 0),
            None => {
                let turned = (self.spun / TURN).fract();
                let breath = 0.5 - 0.5 * (self.spun / BREATH * f64::from(TAU)).cos();
                (
                    quantize(turned),
                    quantize(SHORTEST + (LONGEST - SHORTEST) * breath),
                )
            }
        };
        (start, sweep, quantize(self.opacity.value().clamp(0.0, 1.0)))
    }
}

impl<S: 'static> Widget<S> for ProgressRing {
    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<tondo::accesskit::Node> {
        (!self.done).then(|| super::slider::progress_node(self.fraction))
    }
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ProgressRing = newer(newer_widget);
        let mut change = Change::layout_if(&self.size, &incoming.size);
        if incoming.fraction != self.fraction {
            match incoming.fraction {
                // 从转圈换成有进度：从零走过去，不从上次停的地方。
                Some(fraction) if self.fraction.is_none() => {
                    self.shown.jump_to(0.0);
                    self.shown.set_target(fraction);
                }
                Some(fraction) => self.shown.set_target(fraction),
                None => {}
            }
            change |= Change::ANIMATE | Change::PAINT;
        }
        if incoming.done != self.done {
            self.opacity.set_target(f64::from(!incoming.done));
            change |= Change::ANIMATE;
        }
        self.done = incoming.done;
        self.fraction = incoming.fraction;
        self.size = incoming.size;
        change
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let side = cx.px(self.size).round();
        constraints.fit(Frame::default(), Extent::new(side, side), cx.scale())
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let palette = &cx.theme.palette;
        let bounds = cx.bounds;
        let side = bounds.width.min(bounds.height) as f32;
        let width = (side * THICKNESS).max(cx.px(1.5));
        let radius = (side - width) / 2.0;
        let center = (
            bounds.x as f32 + bounds.width as f32 / 2.0,
            bounds.y as f32 + bounds.height as f32 / 2.0,
        );
        let turn = |quantized: i32| quantized as f32 / 4096.0 * TAU;
        let (start, sweep) = match self.fraction {
            // 从正上方顺时针走。
            Some(_) => (-FRAC_PI_2, turn(self.painted.0).clamp(0.0, TAU)),
            None => (turn(self.painted.0) - FRAC_PI_2, turn(self.painted.1)),
        };
        painter.faded(cx.bounds, self.painted.2 as f32 / 4096.0, |painter| {
            painter.stroke_circle(center, radius, width, palette.high);
            painter.stroke_arc(center, radius, width, (start, sweep), palette.accent);
        });
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let spinning = self.fraction.is_none() && !self.done;
        if spinning {
            self.spun += seconds;
        } else {
            self.shown.step(seconds);
        }
        self.opacity.step(seconds);
        let look = self.look();
        let change = Change::paint_if(&self.painted, &look);
        self.painted = look;
        Animation {
            change,
            running: spinning || !self.shown.is_settled() || !self.opacity.is_settled(),
            ambient: spinning,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(ProgressRing);
