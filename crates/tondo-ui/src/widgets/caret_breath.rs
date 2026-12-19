//! 光标的呼吸：输入框和 Markdown 编辑器共用。

use std::time::Duration;

use tondo::CaretBlink;

/// 光标呼吸（2026-12-15 用户选的，不硬闪）：打字、挪了以后先亮着停一整轮（看得清停在哪），再在亮和半亮之间慢慢
/// 来回，不完全灭掉；呼吸够系统定的时间还没动静就停在亮着（省电）。呼吸靠定时一小步一小步走，不每帧都推：慢慢
/// 变的亮度一秒三十步看不出一格一格，高刷屏上也不跟着多画几倍。
pub(crate) struct Breath {
    timing: CaretBlink,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// 刚动过，亮着停。
    Holding,
    /// 呼吸了多久（秒）。
    Breathing(f64),
    /// 不呼吸了，亮着。
    Resting,
}

/// 呼吸到最暗时多亮。
const DIMMEST: f64 = 0.4;
/// 呼吸一步多久。
const BREATH_STEP: Duration = Duration::from_nanos(1_000_000_000 / 30);

impl Breath {
    pub(crate) fn new() -> Self {
        Self {
            timing: CaretBlink::default(),
            phase: Phase::Resting,
        }
    }

    pub(crate) fn restart(&mut self, timing: CaretBlink) -> Option<Duration> {
        self.timing = timing;
        self.phase = match timing.enabled {
            true => Phase::Holding,
            false => Phase::Resting,
        };
        timing.enabled.then_some(timing.cycle)
    }

    pub(crate) fn stop(&mut self) {
        self.phase = Phase::Resting;
    }

    /// 定时到了：停完了开始呼吸，呼吸着走一步；返回过多久再来。停了以后来的是停之前定的，不管。
    pub(crate) fn wake(&mut self) -> Option<Duration> {
        let step = self.step();
        let elapsed = match self.phase {
            Phase::Holding => 0.0,
            Phase::Breathing(elapsed) => elapsed + step.as_secs_f64(),
            Phase::Resting => return None,
        };
        // 停的那一轮也算在系统定的时间里；呼吸整轮，停下时正好亮着。
        let cycle = self.timing.cycle.as_secs_f64();
        let cycles = ((self.timing.timeout.as_secs_f64() / cycle).round() - 1.0).max(0.0);
        self.phase = match elapsed >= cycles * cycle {
            true => Phase::Resting,
            false => Phase::Breathing(elapsed),
        };
        matches!(self.phase, Phase::Breathing(_)).then_some(step)
    }

    /// 呼吸一步多久：少动画时不渐变，半轮换一次亮、半亮。
    fn step(&self) -> Duration {
        match tondo::reduced_motion() {
            true => self.timing.cycle / 2,
            false => BREATH_STEP,
        }
    }

    pub(crate) fn alpha(&self) -> f32 {
        let Phase::Breathing(elapsed) = self.phase else {
            return 1.0;
        };
        let cycle = self.timing.cycle.as_secs_f64();
        let brightness = match tondo::reduced_motion() {
            true => f64::from(u8::from((elapsed / cycle).fract() < 0.5)),
            false => (1.0 + (elapsed / cycle * std::f64::consts::TAU).cos()) / 2.0,
        };
        (DIMMEST + (1.0 - DIMMEST) * brightness) as f32
    }
}
