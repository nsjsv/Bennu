//! 智能模式（[`tondo::Rendering::Auto`]）下一个窗口什么时候值得用显卡画：大片的画面连着在动（滚动、拖着改大小）时，停下来
//! 一会儿就不用了。
//!
//! 按变了多少像素算，不问屏幕多大、一秒刷新几次：窗口越大、刷新越快，攒得越快，换得也就越早。

use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};
use calloop::{LoopHandle, RegistrationToken};
use tondo::{Damage, Rect};

/// 一帧变了这么多像素才算大片在动：再小的 CPU 画和显卡画差不多。
const LARGE: i64 = 1_000_000;
/// 连着变了这么多像素、动了这么久才换：打开一次显卡要多花几十毫秒 CPU，攒到这里已经够它两倍了。换文件夹那种两成秒的过渡
/// 不值得为它开。
const WORTH: i64 = 100_000_000;
const LASTING: Duration = Duration::from_millis(300);
/// 中间停不到这么久的算连着：滚轮一格一格地滚算，一秒换一个文件夹不算。
const PAUSE: Duration = Duration::from_millis(300);
/// 停下来这么久换回 CPU：再短的话，看一会儿滚一会儿会来回开关显卡。
const CALM: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(crate) struct Motion {
    spell: Option<Spell>,
    /// 值得用显卡，到停下来 [`CALM`] 为止。
    worth_gpu: bool,
}

/// 大片连着在动的一阵。
struct Spell {
    since: Instant,
    last: Instant,
    pixels: i64,
}

impl Motion {
    /// 在 `now` 画了一帧，变了 `damage`。
    pub(crate) fn drawn(&mut self, now: Instant, damage: &Damage) {
        let pixels = damage.rects().iter().map(Rect::area).sum();
        if pixels < LARGE {
            return;
        }
        let spell = match self.spell.take() {
            Some(spell) if now - spell.last <= PAUSE => Spell {
                last: now,
                pixels: spell.pixels + pixels,
                ..spell
            },
            _ => Spell {
                since: now,
                last: now,
                pixels,
            },
        };
        self.worth_gpu |= spell.pixels >= WORTH && spell.last - spell.since >= LASTING;
        self.spell = Some(spell);
    }

    pub(crate) fn wants_gpu(&mut self, now: Instant) -> bool {
        self.worth_gpu &= self.calm_at().is_some_and(|calm| now < calm);
        self.worth_gpu
    }

    /// 用着显卡时，再没有大片在动的话什么时候换回 CPU。
    pub(crate) fn calm_at(&self) -> Option<Instant> {
        let spell = self.spell.as_ref().filter(|_| self.worth_gpu)?;
        Some(spell.last + CALM)
    }
}

/// 在 `calm` 叫 `look`；那以后又动过的，它交回新的时刻，接着等。停下来以后可能再没有一帧，只能定时去看。
pub(crate) fn watch<Client: 'static>(
    event_loop: &LoopHandle<'static, Client>,
    calm: Instant,
    mut look: impl FnMut(&mut Client) -> Option<Instant> + 'static,
) -> RegistrationToken {
    event_loop
        .insert_source(Timer::from_deadline(calm), move |_, _, client| {
            match look(client) {
                Some(later) => TimeoutAction::ToInstant(later),
                None => TimeoutAction::Drop,
            }
        })
        .expect("定时器只排进事件循环自己的表里，不会失败")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_micros(16_667);

    /// 从 `start` 起连着画 `frames` 帧，每帧变 `size` 那么大一块；返回最后一帧画完的时刻。
    fn moving(motion: &mut Motion, start: Instant, frames: u32, size: (i32, i32)) -> Instant {
        let mut damage = Damage::default();
        damage.add(Rect::new(0, 0, size.0, size.1));
        for frame in 0..frames {
            motion.drawn(start + FRAME * frame, &damage);
        }
        start + FRAME * frames
    }

    /// 一秒 60 帧时，连着动到第几帧才值得用显卡。
    fn frames_until_gpu(size: (i32, i32)) -> Option<u32> {
        (1..600).find(|frames| {
            let mut motion = Motion::default();
            let end = moving(&mut motion, Instant::now(), *frames, size);
            motion.wants_gpu(end)
        })
    }

    #[test]
    fn a_larger_window_goes_to_the_gpu_sooner_and_a_small_one_never() {
        let ordinary = frames_until_gpu((1920, 1080)).expect("全高清铺满");
        let large = frames_until_gpu((2560, 1440)).expect("2K 铺满");
        let largest = frames_until_gpu((3840, 2160)).expect("4K 铺满");
        assert!(largest < large && large < ordinary);
        assert!((40..70).contains(&ordinary), "{ordinary}");
        assert!((15..25).contains(&largest), "{largest}");
        assert_eq!(frames_until_gpu((1000, 700)), None);
    }

    /// 换文件夹的过渡（两成秒，整窗都在变）、光标一直闪：显卡睡着的不叫醒。
    #[test]
    fn a_short_transition_or_a_small_change_leaves_the_gpu_asleep() {
        let mut motion = Motion::default();
        let mut end = Instant::now();
        for _ in 0..10 {
            let next = end + Duration::from_millis(500);
            end = moving(&mut motion, next, 12, (3840, 2160));
            assert!(!motion.wants_gpu(end), "一下接一下地换文件夹");
        }
        let end = moving(&mut motion, end, 5000, (2, 30));
        assert!(!motion.wants_gpu(end));
    }

    /// 看一会儿滚一会儿一直用着显卡，真停下来才换回 CPU，再滚又从头算。
    #[test]
    fn the_gpu_stays_through_short_rests_and_is_left_when_all_is_calm() {
        let mut motion = Motion::default();
        let size = (2560, 1440);
        let mut now = moving(&mut motion, Instant::now(), 60, size);
        assert!(motion.wants_gpu(now));
        for _ in 0..3 {
            now += CALM / 2;
            assert!(motion.wants_gpu(now), "歇一下还用着");
            now = moving(&mut motion, now, 2, size);
        }
        let calm = motion.calm_at().expect("用着显卡");
        assert!(motion.wants_gpu(calm - FRAME));
        assert!(!motion.wants_gpu(calm));
        assert_eq!(motion.calm_at(), None);
        let end = moving(&mut motion, calm + FRAME, 2, size);
        assert!(!motion.wants_gpu(end));
    }
}
