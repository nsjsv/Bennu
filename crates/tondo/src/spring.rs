use std::cell::Cell;
use std::f64::consts::PI;

/// 弹簧的软硬。控件不自己调参数，只从这几档里选，整个界面的动作才是一个手感。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringParams {
    /// 越大跟得越紧。
    pub stiffness: f64,
    /// 1 = 刚好不回弹；小于 1 会冲过头一点再回来（要冲过头多少用 [`SpringParams::overshooting`] 算）。大于 1 不支持。
    pub damping_ratio: f64,
    /// 离目标和速度都小于它（按值的单位）就算停下，直接落到目标上，不再要新帧。
    pub rest: f64,
}

impl SpringParams {
    /// 平滑到位的移动和过渡（单选圆点、开关变色、通知升起）：不冲过头，
    /// 约 0.1 秒走到九成。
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
    /// 换位置、换样子（换排序、列表↔网格时的条目，跟着飞的图标）：同一趟的都同时到，不冲过头，约 0.3 秒走完。
    /// 值在 0..=1，是走了几成。原来略冲过头 0.5% 再落回：飞几千像素的条目就冲出去十几像素，回来那十几帧
    /// 条目各挪一两像素，一半挪得一样时整块挪像素加重画别的，比整个重画还慢（5K 一帧 4 毫秒，2026-12-15 量）。
    pub const REARRANGE: SpringParams = SpringParams {
        stiffness: 220.0,
        damping_ratio: 1.0,
        rest: 0.001,
    };
    /// 透明度、颜色的淡入淡出，值在 0..=1。
    pub const FADE: SpringParams = SpringParams {
        stiffness: 260.0,
        damping_ratio: 1.0,
        rest: 0.002,
    };
    /// 收起、消失的淡出，值在 0..=1：比出现快一倍多（约 0.05 秒淡到两成），要走的东西不拦着人。
    pub const FADE_OUT: SpringParams = SpringParams {
        stiffness: 900.0,
        damping_ratio: 1.0,
        rest: 0.002,
    };

    /// 换目标后冲过头 `overshoot`（走的距离的几成）再落回的弹簧：阻尼比按全速起步（见 [`Spring::set_target`]）
    /// 的走法反推。冲过头的量随阻尼比单调变小，但没有反函数，二分找。
    pub fn overshooting(stiffness: f64, overshoot: f64, rest: f64) -> SpringParams {
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..50 {
            let middle = (low + high) / 2.0;
            if kicked_overshoot(middle) > overshoot {
                low = middle;
            } else {
                high = middle;
            }
        }
        SpringParams {
            stiffness,
            damping_ratio: (low + high) / 2.0,
            rest,
        }
    }
}

/// 阻尼比 `ζ`（小于 1）的弹簧全速起步后冲过头多少（走的距离的几成）：第一次速度为零时离目标多远。
fn kicked_overshoot(damping: f64) -> f64 {
    let turning = (1.0 - damping * damping).sqrt();
    let phase = (turning / (1.0 - damping)).atan();
    (2.0 * (1.0 - damping)).sqrt() * (-damping * (PI - phase) / turning).exp()
}

/// 一个跟着目标走的值。换了目标就马上全速朝新目标走、越走越慢停稳（不从静止慢慢起步，按下键第一帧就走出
/// 一大截）；动画中途被打断也不会跳，只是转向。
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

/// 这个线程上是不是少动画：不靠弹簧、自己按时间算样子的（光标呼吸）照它一下一下地变。
pub fn reduced_motion() -> bool {
    REDUCED_MOTION.with(Cell::get)
}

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

    /// 换目标。朝新目标的速度至少是 ω·距离：不冲过头的弹簧这样正好走一条指数曲线，第一帧（60 Hz）走完三成
    /// 左右，越近越慢；原来就朝这边走得更快的（追着指针跑的）接着走。目标没变不碰速度：回弹到一半时每帧
    /// 都设一样的目标，不能每帧重新起步。刚要走、一步都没走又要它留在原处的，停着：带着那股劲会冒出去一下再回来。
    pub fn set_target(&mut self, target: f64) {
        if target == self.target {
            return;
        }
        if target == self.value {
            self.jump_to(target);
            return;
        }
        self.target = target;
        let speed = (target - self.value) * self.params.stiffness.sqrt();
        if (speed > 0.0 && self.velocity < speed) || (speed < 0.0 && self.velocity > speed) {
            self.velocity = speed;
        }
    }

    /// 给它加一个速度，像被拽了一下（往外弹出去一点再回来）。
    pub fn push(&mut self, velocity: f64) {
        self.velocity += velocity;
    }

    /// 换一档软硬，当前的值、速度、目标都不变：拖着走时跟得紧，松手后换回带弹性的那档落位。
    pub fn retune(&mut self, params: SpringParams) {
        self.params = params;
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
        if reduced_motion() {
            self.jump_to(self.target);
            return;
        }
        // 按解析解走，不一小步一小步积分：多长的一帧都准，60 Hz 和 240 Hz 走出来一样，冲过头的量和
        // `overshooting` 算的一样。
        let t = seconds.clamp(0.0, MAX_FRAME);
        let omega = self.params.stiffness.sqrt();
        let decay = self.params.damping_ratio * omega;
        let turning = omega * (1.0 - self.params.damping_ratio.powi(2)).max(0.0).sqrt();
        // 不回弹的弹簧 `turning` 是 0，sin(turning·t)/turning 取极限 t。
        let (cos, sin) = match turning > 1e-9 {
            true => ((turning * t).cos(), (turning * t).sin() / turning),
            false => (1.0, t),
        };
        let (offset, velocity) = (self.value - self.target, self.velocity);
        let fading = (-decay * t).exp();
        self.value = self.target + fading * (offset * cos + (velocity + decay * offset) * sin);
        self.velocity =
            fading * (velocity * cos - (decay * velocity + omega * omega * offset) * sin);
        // 速度按 ω·离目标多远比：全速起步、不回弹的弹簧离目标不到 `rest` 时正好也慢到这么多，一到就停。
        let rest = self.params.rest;
        if (self.value - self.target).abs() < rest && self.velocity.abs() < rest * omega {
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
    fn a_new_target_is_headed_for_at_once_at_full_speed() {
        // 第一帧（60 Hz）就走出三成，不从静止慢慢起步。
        let mut spring = Spring::new(0.0, SpringParams::MOTION);
        spring.set_target(100.0);
        spring.step(1.0 / 60.0);
        let first = spring.value();
        assert!(first > 30.0, "{first}");
        // 半路掉头：马上朝新目标走，不先冲过去再回来。
        spring.set_target(-100.0);
        spring.step(1.0 / 60.0);
        assert!(spring.value() < first - 20.0, "{}", spring.value());
        // 原来就朝这边走得更快的接着走，不减速。
        let velocity = spring.velocity();
        spring.set_target(spring.value() - 1.0);
        assert_eq!(spring.velocity(), velocity);
        // 目标没变不碰速度：每帧设一样的目标不会每帧重新起步。
        spring.step(1.0 / 60.0);
        let velocity = spring.velocity();
        spring.set_target(spring.target());
        assert_eq!(spring.velocity(), velocity);
    }

    #[test]
    fn called_back_before_the_first_step_it_never_leaves() {
        let mut spring = Spring::new(0.0, SpringParams::REARRANGE);
        spring.set_target(1.0);
        spring.set_target(0.0);
        assert!(spring.is_settled());
    }

    #[test]
    fn the_motion_is_the_same_at_any_frame_rate() {
        for params in [SpringParams::MOTION, SpringParams::REARRANGE] {
            let at = |hertz: u32| {
                let mut spring = Spring::new(0.0, params);
                spring.set_target(1.0);
                for _ in 0..hertz / 10 {
                    spring.step(1.0 / f64::from(hertz));
                }
                spring.value()
            };
            assert!((at(60) - at(240)).abs() < 1e-9, "{params:?}");
        }
    }

    #[test]
    fn an_overshooting_spring_overshoots_as_much_as_asked() {
        for overshoot in [0.03, 0.125, 0.25] {
            let mut spring = Spring::new(0.0, SpringParams::overshooting(500.0, overshoot, 1e-4));
            spring.set_target(1.0);
            let mut peak: f64 = 0.0;
            for _ in 0..1000 {
                spring.step(1.0 / 1000.0);
                peak = peak.max(spring.value());
            }
            assert!((peak - 1.0 - overshoot).abs() < 1e-3, "{overshoot}：{peak}");
        }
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
