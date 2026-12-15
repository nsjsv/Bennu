use std::cell::Cell;

/// 弹簧的软硬。控件不自己调参数，只从这几档里选，整个界面的动作才是一个手感。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringParams {
    /// 越大跟得越紧。
    pub stiffness: f64,
    /// 1 = 刚好不回弹；小于 1 会冲过头一点再回来。
    pub damping_ratio: f64,
    /// 离目标和速度都小于它（按值的单位）就算停下，直接落到目标上，不再要新帧。
    pub rest: f64,
}

impl SpringParams {
    /// 平滑到位的移动和过渡（单选圆点、开关变色、通知升起）：不冲过头，
    /// 约 0.15 秒走到九成。
    pub const MOTION: SpringParams = SpringParams {
        stiffness: 600.0,
        damping_ratio: 1.0,
        rest: 0.25,
    };
    /// 滚动：不回弹，否则内容会抖。
    pub const SCROLL: SpringParams = SpringParams {
        stiffness: 300.0,
        damping_ratio: 1.0,
        rest: 0.25,
    };
    /// 换位置、换样子（换排序、列表↔网格时的条目，跟着飞的图标）：同一趟的都同时到，略冲过头一点再
    /// 落回，约 0.35 秒走完。值在 0..=1，是走了几成。
    pub const REARRANGE: SpringParams = SpringParams {
        stiffness: 220.0,
        damping_ratio: 0.86,
        rest: 0.001,
    };
    /// 透明度、颜色的淡入淡出，值在 0..=1。
    pub const FADE: SpringParams = SpringParams {
        stiffness: 260.0,
        damping_ratio: 1.0,
        rest: 0.002,
    };
    /// 收起、消失的淡出，值在 0..=1：比出现快一倍多（约 0.1 秒淡到两成），要走的东西不拦着人。
    pub const FADE_OUT: SpringParams = SpringParams {
        stiffness: 900.0,
        damping_ratio: 1.0,
        rest: 0.002,
    };
}

/// 一个跟着目标走的值。换目标时接着当前速度走，所以动画中途被打断也不会跳。
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    value: f64,
    velocity: f64,
    target: f64,
    params: SpringParams,
}

thread_local! {
    /// 这个线程上的弹簧不动画、直接到位（系统设置里的「少动画」）。按线程记：界面在自己的线程上推弹簧，
    /// 同一个进程里别的界面（测试）不受影响。
    static REDUCED_MOTION: Cell<bool> = const { Cell::new(false) };
}

/// 这个线程（界面线程）上的弹簧从此直接到位、不动画（`true`），或者照常动画。
pub fn set_reduced_motion(reduced: bool) {
    REDUCED_MOTION.with(|cell| cell.set(reduced));
}

/// 积分步长上限。帧间隔可能很长（高刷屏以外、刚从空闲醒来），一步跨太大弹簧会发散。
const MAX_STEP: f64 = 1.0 / 240.0;
/// 一帧最多推进这么久：窗口被挡住好几秒后回来，动画直接接着走，不追赶。
const MAX_FRAME: f64 = 1.0 / 20.0;

impl Spring {
    pub fn new(value: f64, params: SpringParams) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            params,
        }
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    pub fn velocity(&self) -> f64 {
        self.velocity
    }

    pub fn is_settled(&self) -> bool {
        self.value == self.target && self.velocity == 0.0
    }

    pub fn set_target(&mut self, target: f64) {
        self.target = target;
    }

    /// 换一档软硬，当前的值、速度、目标都不变：拖着走时跟得紧，松手后换回带弹性的那档落位。
    pub fn retune(&mut self, params: SpringParams) {
        self.params = params;
    }

    /// 给它加一个速度，像被推了一下：按下这种要马上有反应的动作，不必从静止慢慢加速起步。
    pub fn push(&mut self, velocity: f64) {
        self.velocity += velocity;
    }

    /// 值和目标一起挪 `distance`，速度不变：跟着的东西整个挪了（滚动），动到一半的接着动，不重新起步。
    pub fn shift(&mut self, distance: f64) {
        self.value += distance;
        self.target += distance;
    }

    /// 直接落到某个值，不要动画（触控板拖着走、窗口尺寸变了）。
    pub fn jump_to(&mut self, value: f64) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn step(&mut self, seconds: f64) {
        if self.is_settled() {
            return;
        }
        if REDUCED_MOTION.with(Cell::get) {
            self.jump_to(self.target);
            return;
        }
        let damping = 2.0 * self.params.damping_ratio * self.params.stiffness.sqrt();
        let mut remaining = seconds.clamp(0.0, MAX_FRAME);
        while remaining > 0.0 {
            let step = remaining.min(MAX_STEP);
            let acceleration =
                -self.params.stiffness * (self.value - self.target) - damping * self.velocity;
            self.velocity += acceleration * step;
            self.value += self.velocity * step;
            remaining -= step;
        }
        let rest = self.params.rest;
        if (self.value - self.target).abs() < rest && self.velocity.abs() < rest * 10.0 {
            self.jump_to(self.target);
        }
    }
}

/// 松手后按惯性滑行，速度按指数衰减。
#[derive(Clone, Copy, Debug)]
pub struct Inertia {
    velocity: f64,
}

impl Inertia {
    /// 速度衰减到 1/e 的时间。
    const TIME_CONSTANT: f64 = 0.33;
    /// 每秒低于这么多单位就停。
    const STOP_SPEED: f64 = 15.0;

    pub fn new(velocity: f64) -> Option<Self> {
        (velocity.abs() >= Self::STOP_SPEED).then_some(Self { velocity })
    }

    /// 推进 `seconds`，返回这段时间走过的距离；停下以后返回 `None`。
    pub fn step(&mut self, seconds: f64) -> Option<f64> {
        let seconds = seconds.clamp(0.0, MAX_FRAME);
        let decay = (-seconds / Self::TIME_CONSTANT).exp();
        // 指数衰减在这段时间里的精确积分。
        let distance = self.velocity * Self::TIME_CONSTANT * (1.0 - decay);
        self.velocity *= decay;
        (self.velocity.abs() >= Self::STOP_SPEED).then_some(distance)
    }
}

#[cfg(test)]
mod tests {
    use super::{set_reduced_motion, Inertia, Spring, SpringParams};

    fn run(spring: &mut Spring, seconds: f64) {
        let frames = (seconds * 60.0) as usize;
        for _ in 0..frames {
            spring.step(1.0 / 60.0);
        }
    }

    #[test]
    fn spring_settles_exactly_on_target() {
        let mut spring = Spring::new(0.0, SpringParams::MOTION);
        spring.set_target(200.0);
        run(&mut spring, 1.5);
        assert!(spring.is_settled());
        assert_eq!(spring.value(), 200.0);
    }

    #[test]
    fn no_preset_overshoots() {
        for params in [
            SpringParams::MOTION,
            SpringParams::SCROLL,
            SpringParams::FADE,
            SpringParams::FADE_OUT,
        ] {
            let mut spring = Spring::new(0.0, params);
            spring.set_target(100.0);
            let mut peak: f64 = 0.0;
            for _ in 0..120 {
                spring.step(1.0 / 60.0);
                peak = peak.max(spring.value());
            }
            assert!(peak <= 100.0, "{params:?} 冲过头到 {peak}");
        }
    }

    #[test]
    fn retargeting_keeps_velocity() {
        let mut spring = Spring::new(0.0, SpringParams::MOTION);
        spring.set_target(100.0);
        run(&mut spring, 0.1);
        let velocity = spring.velocity();
        spring.set_target(-100.0);
        assert_eq!(spring.velocity(), velocity, "换目标不应清掉速度");
    }

    #[test]
    fn with_reduced_motion_springs_land_in_one_step_on_this_thread_only() {
        set_reduced_motion(true);
        let mut spring = Spring::new(0.0, SpringParams::MOTION);
        spring.set_target(100.0);
        spring.step(1.0 / 60.0);
        assert!(spring.is_settled() && spring.value() == 100.0);
        let elsewhere = std::thread::spawn(|| {
            let mut spring = Spring::new(0.0, SpringParams::MOTION);
            spring.set_target(100.0);
            spring.step(1.0 / 60.0);
            spring.value()
        });
        assert!(elsewhere.join().unwrap() < 100.0, "别的线程照常动画");
        set_reduced_motion(false);
        spring.set_target(0.0);
        spring.step(1.0 / 60.0);
        assert!(spring.value() > 0.0, "关了以后照常动画");
    }

    #[test]
    fn inertia_travels_a_bounded_distance_and_stops() {
        let mut inertia = Inertia::new(3000.0).unwrap();
        let mut travelled = 0.0;
        let mut frames = 0;
        while let Some(distance) = inertia.step(1.0 / 60.0) {
            travelled += distance;
            frames += 1;
            assert!(frames < 600, "应该在几秒内停下");
        }
        // 总距离趋近 v·τ = 990。
        assert!((900.0..1000.0).contains(&travelled), "{travelled}");
        assert!(Inertia::new(5.0).is_none(), "太慢不滑");
    }
}
