//! 果冻似的动作（2026-12-12 用户选了「全套 Q 弹」，又嫌不明显，加大了）：移动的东西两头各一个弹簧，
//! 往哪边走哪头领着、跟得紧，后头那头软、跟不上，所以走的时候拉长；到了领头的冲过头，后头的追上来
//! 把它挤短，再弹回原长停住。弹出的东西宽和高各一个弹簧，从小一点弹到原大，冲过头、两个方向错开着
//! 晃一下再落回。

use tondo::{Spring, SpringParams};

use super::press::quantize;

/// 两头的弹簧离目标和速度都小于它就停（单位跟着 [`JellySpan`]）。
const REST: f64 = 0.0005;
/// 领头那一头：跟得紧。
const LEAD_STIFFNESS: f64 = 900.0;
/// 后头那一头：软，走的时候落在后面把东西拉长，到了冲过领头的、把东西挤短。
const TRAIL_STIFFNESS: f64 = 230.0;
/// 领头那一头冲过头多少：走得比自己短时是走的距离的这么多，走得远时最多是自己长度的这么多。
/// 只按距离算的话，跳十行就冲过两行，像甩出去了。
const LEAD_OVERSHOOT: f64 = 0.12;
/// 后头那一头冲过头多少（算法同上）：到了以后东西最多被挤短这么多。
const TRAIL_OVERSHOOT: f64 = 0.07;
/// 走的时候最多拉长出去自己长度的几倍：拉长跟着距离涨，跳得远了不封顶会拉成一长条。
const MAX_STRETCH: f64 = 0.8;
/// 拖着走时领头那一头紧跟指针，只抹掉指针事件之间的小跳动。
const DRAG_LEAD: SpringParams = SpringParams {
    stiffness: 1600.0,
    damping_ratio: 1.0,
    rest: REST,
};
// 下面几档的阻尼比是 `SpringParams::overshooting` 按冲过头多少算出来的（写成常量免得每次用都算），
// `presets_overshoot_as_much_as_they_say` 核对。
/// 拖着走时后头那一头：拖得快拉得长，停下来追上、晃一下（冲过头 3%）。
const DRAG_TRAIL: SpringParams = SpringParams {
    stiffness: 650.0,
    damping_ratio: 0.8445,
    rest: REST,
};
/// 到位时冲过头约一成（12.5%）再落回（打勾、点选的圆点、通知升起），约 0.3 秒停稳。
pub(crate) const BOUNCE: SpringParams = SpringParams {
    stiffness: 500.0,
    damping_ratio: 0.683,
    rest: 0.001,
};
/// 弹出时宽度的弹簧：冲过头 16%，从 0.88 弹到原大时大出约 2%。
const POP_WIDTH: SpringParams = SpringParams {
    stiffness: 600.0,
    damping_ratio: 0.6391,
    rest: REST,
};
/// 弹出时高度的弹簧：比宽度慢一点、软一点（冲过头 20%），两个方向错开着晃，才像果冻。
const POP_HEIGHT: SpringParams = SpringParams {
    stiffness: 390.0,
    damping_ratio: 0.5941,
    rest: REST,
};
/// 慢慢滑时领头、后头的硬度：大约三分之一秒走完。
const DRIFT_LEAD_STIFFNESS: f64 = 300.0;
const DRIFT_TRAIL_STIFFNESS: f64 = 120.0;
/// 弹出的东西从这么大开始。
const POP_FROM: f64 = 0.88;
/// 收起时缩回到多大。
const POP_OUT: f64 = 0.96;

/// 在一条轴上占的一段（选中块的上下边、圆钮的左右边），单位取被移动的东西自己的长度（第几行、第几段、
/// 圆钮和它走的距离差不多长的开关）；不是的用 [`JellySpan::set_own_length`] 说明自己多长。
pub(crate) struct JellySpan {
    start: Spring,
    end: Spring,
    /// 被移动的东西按这里的单位有多长：冲过头、拉长的上限按它算。
    own_length: f64,
    /// 最近一次是不是往大的那边走：拉长封顶时动后头那一头。
    forward: bool,
}

impl JellySpan {
    pub(crate) fn new(start: f64, end: f64) -> Self {
        Self {
            start: Spring::new(start, DRAG_TRAIL),
            end: Spring::new(end, DRAG_TRAIL),
            own_length: 1.0,
            forward: true,
        }
    }

    /// 被移动的东西比单位短得多（滑块圆钮只占轨道的一小段）：晃多少按它自己的长度算，不按整条轨道。
    pub(crate) fn set_own_length(&mut self, length: f64) {
        self.own_length = length;
    }

    pub(crate) fn jump_to(&mut self, start: f64, end: f64) {
        self.start.jump_to(start);
        self.end.jump_to(end);
    }

    /// 跟着的东西两头各挪了 `start`、`end`（滚了、变了大小）：两头连同目标一起挪，路上的接着走。
    pub(crate) fn shift(&mut self, start: f64, end: f64) {
        self.start.shift(start);
        self.end.shift(end);
    }

    /// 走到 `start..end`：往前走（往大的那边）时 `end` 领头，往回走时 `start` 领头。
    pub(crate) fn move_to(&mut self, start: f64, end: f64) {
        let distance = (start - self.start.value())
            .abs()
            .max((end - self.end.value()).abs());
        let near = (self.own_length / distance).min(1.0);
        self.aim(
            start,
            end,
            SpringParams::overshooting(LEAD_STIFFNESS, LEAD_OVERSHOOT * near, REST),
            SpringParams::overshooting(TRAIL_STIFFNESS, TRAIL_OVERSHOOT * near, REST),
        );
    }

    /// 慢一点滑过去（Ctrl 点加上时分出来的那一滴在路上飞，要看得清）：领头那一头先走，后头软软
    /// 地跟，冲过头的幅度和 [`Self::move_to`] 一样。
    pub(crate) fn drift_to(&mut self, start: f64, end: f64) {
        self.aim(
            start,
            end,
            SpringParams::overshooting(DRIFT_LEAD_STIFFNESS, LEAD_OVERSHOOT, REST),
            SpringParams::overshooting(DRIFT_TRAIL_STIFFNESS, TRAIL_OVERSHOOT, REST),
        );
    }

    /// 拖着走：领头那一头紧跟，后头的软一点追。
    pub(crate) fn follow(&mut self, start: f64, end: f64) {
        self.aim(start, end, DRAG_LEAD, DRAG_TRAIL);
    }

    fn aim(&mut self, start: f64, end: f64, lead: SpringParams, trail: SpringParams) {
        self.forward = start + end > self.start.value() + self.end.value();
        let (leading, trailing) = if self.forward {
            (&mut self.end, &mut self.start)
        } else {
            (&mut self.start, &mut self.end)
        };
        leading.retune(lead);
        trailing.retune(trail);
        self.start.set_target(start);
        self.end.set_target(end);
    }

    /// 被拽一下：朝大的那边（`forward`）或小的那边的那一头往外弹出去一点再回来（Ctrl 点加上时，
    /// 新的那块从这块分出去）。`velocity` 是那一头被甩出去的速度（单位每秒）。
    pub(crate) fn tug(&mut self, forward: bool, velocity: f64) {
        match forward {
            true => self.end.push(velocity),
            false => self.start.push(-velocity),
        }
    }

    pub(crate) fn step(&mut self, seconds: f64) {
        self.start.step(seconds);
        self.end.step(seconds);
    }

    pub(crate) fn is_settled(&self) -> bool {
        self.start.is_settled() && self.end.is_settled()
    }

    /// 现在的两头。到了以后被挤短时可能比目标短，圆钮那种目标长度为零的会 `start > end`：
    /// 画的时候照样按 `end - start` 加上圆钮自己的长度。
    pub(crate) fn edges(&self) -> (f64, f64) {
        let (start, end) = (self.start.value(), self.end.value());
        let (target_start, target_end) = self.target();
        let stretch = (end - start) - (target_end - target_start);
        if stretch <= 0.0 {
            return (start, end);
        }
        // 拉长平滑地封顶：短距离几乎不变，跳得远也不超过上限。
        let limit = MAX_STRETCH * self.own_length;
        let cut = stretch - limit * (stretch / limit).tanh();
        if self.forward {
            (start + cut, end)
        } else {
            (start, end - cut)
        }
    }

    /// 要去的两头。
    pub(crate) fn target(&self) -> (f64, f64) {
        (self.start.target(), self.end.target())
    }

    /// 取整后的两头：变了才重画。
    pub(crate) fn look(&self) -> (i32, i32) {
        let (start, end) = self.edges();
        (quantize(start), quantize(end))
    }
}

/// 圆钮被拉成 `length` 长时另一个方向的粗细：拉长就变扁、挤短就鼓起来，像捏着的软糖；
/// 最扁到四分之三，最鼓到 1.2 倍（开关的圆钮再鼓就碰到轨道边了）。
pub(crate) fn squeezed(thickness: f32, length: f32) -> f32 {
    (thickness * (thickness / length).sqrt()).clamp(0.75 * thickness, 1.2 * thickness)
}

/// 弹出来的东西（菜单、提示）宽和高各缩放多少。
pub(crate) struct JellyPop {
    width: Spring,
    height: Spring,
}

impl JellyPop {
    /// 藏着：停在弹出前那么小。
    pub(crate) fn hidden() -> Self {
        Self {
            width: Spring::new(POP_FROM, POP_WIDTH),
            height: Spring::new(POP_FROM, POP_HEIGHT),
        }
    }

    /// 被拉成宽 `width`、高 `height` 倍时松了手：接着调 [`Self::grow`] 弹回原大，两个方向错开着晃（从输入框尾巴上
    /// 扯下来的确定按钮）。都是 1 就是停在原大。
    pub(crate) fn released(width: f64, height: f64) -> Self {
        Self {
            width: Spring::new(width, POP_WIDTH),
            height: Spring::new(height, POP_HEIGHT),
        }
    }

    /// 弹到原大；还没缩完又要出来的接着现在的样子长回去。
    pub(crate) fn grow(&mut self) {
        self.width.retune(POP_WIDTH);
        self.height.retune(POP_HEIGHT);
        self.width.set_target(1.0);
        self.height.set_target(1.0);
    }

    /// 收起：跟着淡出一起快快地缩回一点。
    pub(crate) fn shrink(&mut self) {
        for spring in [&mut self.width, &mut self.height] {
            spring.retune(SpringParams::FADE_OUT);
            spring.set_target(POP_OUT);
        }
    }

    pub(crate) fn step(&mut self, seconds: f64) {
        self.width.step(seconds);
        self.height.step(seconds);
    }

    pub(crate) fn is_settled(&self) -> bool {
        self.width.is_settled() && self.height.is_settled()
    }

    /// 取整后的宽、高倍数（×4096）：变了才重画。
    pub(crate) fn look(&self) -> (i32, i32) {
        (quantize(self.width.value()), quantize(self.height.value()))
    }
}

/// 取整后的倍数换回小数：画的时候用。
pub(crate) fn pop_scale(look: (i32, i32)) -> (f32, f32) {
    (look.0 as f32 / 4096.0, look.1 as f32 / 4096.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 走一秒，返回 (最长, 最短, 领头冲到最远)。
    fn run(span: &mut JellySpan) -> (f64, f64, f64) {
        let (mut longest, mut shortest, mut furthest) = (f64::MIN, f64::MAX, f64::MIN);
        for _ in 0..240 {
            span.step(1.0 / 240.0);
            let (start, end) = span.edges();
            longest = longest.max(end - start);
            shortest = shortest.min(end - start);
            furthest = furthest.max(end);
        }
        (longest, shortest, furthest)
    }

    #[test]
    fn a_moving_span_stretches_overshoots_gets_squashed_and_settles_exactly() {
        let mut span = JellySpan::new(0.0, 1.0);
        span.move_to(1.0, 2.0);
        let (longest, shortest, furthest) = run(&mut span);
        assert!(longest > 1.25 && longest < 1.45, "走的时候拉长：{longest}");
        assert!(
            furthest > 2.07 && furthest < 2.15,
            "领头冲过头看得出来：{furthest}"
        );
        assert!(
            shortest > 0.88 && shortest < 0.97,
            "到了被挤短一点：{shortest}"
        );
        assert!(span.is_settled());
        assert_eq!(span.edges(), (1.0, 2.0));
    }

    #[test]
    fn a_far_move_wobbles_no_more_than_a_near_one() {
        let mut span = JellySpan::new(0.0, 1.0);
        span.move_to(30.0, 31.0);
        let (longest, shortest, furthest) = run(&mut span);
        assert!(longest <= 1.0 + MAX_STRETCH, "拉长封顶：{longest}");
        assert!(furthest - 31.0 < 0.2, "冲过头不随距离涨：{furthest}");
        assert!(shortest > 0.85, "{shortest}");
        assert_eq!(span.edges(), (30.0, 31.0));
    }

    #[test]
    fn a_short_knob_wobbles_by_its_own_length_not_the_units() {
        // 圆钮只占轨道的十分之一：从头跳到尾，冲过头、拉长都按圆钮算。
        let mut span = JellySpan::new(0.0, 0.0);
        span.set_own_length(0.1);
        span.move_to(1.0, 1.0);
        let (longest, shortest, furthest) = run(&mut span);
        assert!(longest <= 0.1 * MAX_STRETCH, "{longest}");
        assert!(furthest - 1.0 < 0.02, "{furthest}");
        assert!(shortest > -0.015, "挤短也按圆钮算：{shortest}");
    }

    #[test]
    fn going_back_the_start_leads() {
        let mut span = JellySpan::new(3.0, 4.0);
        span.move_to(0.0, 1.0);
        span.step(1.0 / 30.0);
        let (start, end) = span.edges();
        assert!(
            3.0 - start > 4.0 - end,
            "往回走时前头那头先走：{start} {end}"
        );
    }

    #[test]
    fn a_knob_thins_when_stretched_and_bulges_when_squashed_within_limits() {
        assert_eq!(squeezed(18.0, 18.0), 18.0);
        assert!(squeezed(18.0, 24.0) < 18.0);
        assert!(squeezed(18.0, 15.0) > 18.0);
        assert_eq!(squeezed(18.0, 1000.0), 18.0 * 0.75);
        assert_eq!(squeezed(18.0, 1.0), 18.0 * 1.2);
    }

    #[test]
    fn presets_overshoot_as_much_as_they_say() {
        use crate::widgets::press::RELEASE;
        for (params, overshoot) in [
            (DRAG_TRAIL, 0.03),
            (BOUNCE, 0.125),
            (POP_WIDTH, 0.16),
            (POP_HEIGHT, 0.2),
            (RELEASE, 0.25),
        ] {
            let solved = SpringParams::overshooting(params.stiffness, overshoot, params.rest);
            assert!(
                (params.damping_ratio - solved.damping_ratio).abs() < 1e-3,
                "{params:?} 应是 {}",
                solved.damping_ratio
            );
        }
    }

    #[test]
    fn a_bounce_overshoots_about_a_tenth_and_settles_exactly() {
        let mut spring = Spring::new(0.0, BOUNCE);
        spring.set_target(1.0);
        let mut highest: f64 = 0.0;
        for _ in 0..240 {
            spring.step(1.0 / 120.0);
            highest = highest.max(spring.value());
        }
        assert!(highest > 1.08 && highest < 1.15, "{highest}");
        assert!(spring.is_settled());
    }

    #[test]
    fn a_pop_overshoots_with_width_and_height_out_of_step_and_settles_at_full_size() {
        let mut pop = JellyPop::hidden();
        pop.grow();
        let (mut widest, mut tallest, mut apart): (f32, f32, f32) = (0.0, 0.0, 0.0);
        for _ in 0..240 {
            pop.step(1.0 / 240.0);
            let (width, height) = pop_scale(pop.look());
            widest = widest.max(width);
            tallest = tallest.max(height);
            apart = apart.max((width - height).abs());
        }
        assert!(widest > 1.01 && widest < 1.03, "{widest}");
        assert!(tallest > 1.01 && tallest < 1.03, "{tallest}");
        assert!(apart > 0.008, "两个方向错开着晃：{apart}");
        assert!(pop.is_settled());
        assert_eq!(pop_scale(pop.look()), (1.0, 1.0));
    }
}
