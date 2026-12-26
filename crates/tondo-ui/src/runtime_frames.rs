//! 画帧的统计报给应用（[`App::frame_stats`]）：一阵（接连画到不再要帧）画完报一次，画得久的一阵里
//! 每半秒也报一次。每帧都报的话，显示这个数就得再画一帧、这一帧又得报，没完没了，还会让每一帧多一次
//! 重新描述、量出来的数不准。只为把上一阵的数显示出来而多画的那一阵（「回声」）不报；中间来了输入就
//! 不算回声。
//!
//! 帧率按各帧开始的时刻之间隔多久算（平台在屏幕刷新的帧回调里开始画），不是画一帧花多久：画得慢了
//! 赶不上一次刷新就隔两次，帧率掉下来，1% low 抓的就是这个。

use std::collections::VecDeque;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use tondo::{Application, Damage, WindowId};

use super::Runtime;
use crate::App;

/// 最多记最近多少帧的间隔：转圈那种一直在画的一阵没完没了，平均、1% low 只看最近这些。
const KEEP: usize = 1000;
/// 一直在画时多久报一次；刷新率按最近这么长算。
const LIVE_EVERY: Duration = Duration::from_millis(500);

/// 设了 `TONDO_SLOW_FRAMES` 时，画一帧（重新描述、排版、画，不含交给合成器）超过这么久就往 stderr 记一行。
const SLOW: Duration = Duration::from_millis(4);
static REPORT_SLOW: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("TONDO_SLOW_FRAMES").is_some());

/// 一阵画帧的统计。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStats {
    /// 这一阵到现在画了几帧。
    pub frames: usize,
    /// 画得最慢的一帧花了多久（排版加画，不含交给合成器）。
    pub slowest: Duration,
    /// 最近半秒每秒几帧（刷新率）、这一阵平均每秒几帧、最慢的百分之一（至少一帧）平均下来每秒几帧
    /// （1% low）。只画了一帧的没有间隔，都是 `None`。
    pub rate: Option<f64>,
    pub average: Option<f64>,
    pub low: Option<f64>,
    /// 还在画（画得久的一阵里每半秒报一次）；假的是这一阵画完了。
    pub ongoing: bool,
}

#[derive(Default)]
pub(super) struct Frames {
    count: usize,
    slowest: Duration,
    /// 各帧开始的时刻之间隔多久（最近 [`KEEP`] 个），上一帧开始的时刻。
    gaps: VecDeque<Duration>,
    last_start: Option<Instant>,
    /// 这一阵上次报的时刻。
    reported_at: Option<Instant>,
    /// 上一阵报了、应用要重新描述：接下来这一阵只是显示它。
    echo: bool,
}

impl Frames {
    fn add(&mut self, start: Instant, cost: Duration) {
        self.count += 1;
        self.slowest = self.slowest.max(cost);
        if let Some(last) = self.last_start {
            self.gaps.push_back(start.saturating_duration_since(last));
            if self.gaps.len() > KEEP {
                self.gaps.pop_front();
            }
        }
        self.last_start = Some(start);
    }

    /// 来了输入：接下来画的不只是显示上一阵的数。
    pub(super) fn interrupted(&mut self) {
        self.echo = false;
    }

    fn stats(&self, ongoing: bool) -> FrameStats {
        let rate_of = |gaps: &[Duration]| {
            let total: Duration = gaps.iter().sum();
            (!gaps.is_empty() && !total.is_zero()).then(|| gaps.len() as f64 / total.as_secs_f64())
        };
        let gaps: Vec<Duration> = self.gaps.iter().copied().collect();
        // 刷新率：从最近一帧往回数，数够半秒为止。
        let mut recent = 0;
        let mut span = Duration::ZERO;
        while recent < gaps.len() && span < LIVE_EVERY {
            span += gaps[gaps.len() - 1 - recent];
            recent += 1;
        }
        let mut slowest = gaps.clone();
        slowest.sort_unstable_by(|a, b| b.cmp(a));
        slowest.truncate((gaps.len() / 100).max(1));
        FrameStats {
            frames: self.count,
            slowest: self.slowest,
            rate: rate_of(&gaps[gaps.len() - recent..]),
            average: rate_of(&gaps),
            low: rate_of(&slowest),
            ongoing,
        }
    }
}

impl<A: App> Runtime<A> {
    /// 窗口 `window` 画完一帧（开始于 `start`，花了 `cost`，报了 `damage`）：一阵画完了报（不是回声
    /// 的话），还在画的每半秒报一次。什么都没变的一帧不算：平台不把它交给合成器，屏幕上没有这一帧
    /// （别的窗口改了共用的状态、这个窗口重新描述完什么都没变，就会画这么一帧）。
    pub(super) fn tally_frame(
        &mut self,
        window: WindowId,
        start: Instant,
        cost: Duration,
        damage: &Damage,
    ) {
        if cost > SLOW && *REPORT_SLOW {
            eprintln!("[slow frame] {cost:?} window {window}");
        }
        let ongoing = self.wants_frame(window);
        let (common, pane) = self.enter(window);
        if !damage.is_empty() || pane.tree.has_damage() {
            pane.frames.add(start, cost);
        }
        if !ongoing {
            let frames = std::mem::take(&mut pane.frames);
            if frames.count == 0 || frames.echo {
                return;
            }
            if common.app.frame_stats(window, frames.stats(false)) {
                common.view_stale = true;
                pane.frames.echo = true;
            }
            return;
        }
        if pane.frames.count == 0 {
            return;
        }
        let reported_at = *pane.frames.reported_at.get_or_insert(start);
        if start.saturating_duration_since(reported_at) >= LIVE_EVERY {
            pane.frames.reported_at = Some(start);
            let stats = pane.frames.stats(true);
            common.view_stale |= common.app.frame_stats(window, stats);
        }
    }
}
