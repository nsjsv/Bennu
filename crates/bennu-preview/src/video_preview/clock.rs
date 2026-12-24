//! 视频播放的时钟：照墙钟匀速走；有声音时和听到的那一刻对着，差了就慢慢补上（画面跟着声音走，又不跟着声卡
//! 报数的毛刺一跳一跳）。
//! 帧流订阅和引擎（进度条、时间）读同一个时钟；暂停时帧流停在等待上，ffmpeg 被管道背压挂起，
//! 继续时不用重开。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use crate::audio_preview::{PlaybackExchange, SoundPosition};
use crate::preview_config::PlaybackSpeed;

/// 等的时候最多睡这么久就再看一眼。
const MAX_WAIT_SLICE: Duration = Duration::from_millis(50);
/// 和声音差的这一截多久补上。差最多的时候（`FOLLOW_LIMIT`）快慢也不过一半，看不出来。
const CATCH_UP: Duration = Duration::from_millis(500);
/// 差得比这还多就直接跳过去：慢慢补要补好几秒，嘴一直对不上。
const FOLLOW_LIMIT: Duration = Duration::from_millis(250);

pub struct PlaybackClock {
    state: Mutex<ClockState>,
    resumed: Notify,
}

struct ClockState {
    /// 上次定位（打开、跳转、暂停、和声音对过）时的位置。
    origin: Duration,
    /// 在走就是从什么时候开始走的；暂停时是 None。
    running_since: Option<Instant>,
    /// 墙钟一秒走过视频的几秒。
    speed: PlaybackSpeed,
    source: ClockSource,
}

impl ClockState {
    fn position(&mut self, now: Instant) -> Duration {
        let Some(since) = self.running_since else {
            return self.origin;
        };
        let elapsed = now.saturating_duration_since(since);
        let on_the_wall = self.origin + elapsed.mul_f64(self.speed.factor());
        match &self.source {
            ClockSource::Wall => on_the_wall,
            ClockSource::AwaitingAudio => self.origin,
            ClockSource::Audio(exchange) => {
                let position = following(on_the_wall, elapsed, exchange.sound_position(now));
                self.origin = position;
                self.running_since = Some(now);
                position
            }
        }
    }

    /// 从 `position` 起重新计时，走着的接着走。
    fn rebase(&mut self, position: Duration) {
        self.origin = position;
        if self.running_since.is_some() {
            self.running_since = Some(Instant::now());
        }
    }
}

enum ClockSource {
    Wall,
    /// 有音轨但声音还没起来：停在 `origin`，画面等声音。
    AwaitingAudio,
    Audio(Arc<PlaybackExchange>),
}

/// 离上次对过去了 `elapsed`，照墙钟该走到 `on_the_wall`，声音在 `sound`：现在算走到哪。
fn following(on_the_wall: Duration, elapsed: Duration, sound: SoundPosition) -> Duration {
    // 声音停在那里（还没放出来、断了）：画面不越过它，停下来等。
    if !sound.advancing {
        return on_the_wall.min(sound.position);
    }
    let apart = sound.position.abs_diff(on_the_wall);
    if apart > FOLLOW_LIMIT {
        return sound.position;
    }
    let made_up = apart.mul_f64(elapsed.div_duration_f64(CATCH_UP).min(1.0));
    if sound.position > on_the_wall {
        on_the_wall + made_up
    } else {
        on_the_wall - made_up
    }
}

impl std::fmt::Debug for PlaybackClock {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PlaybackClock")
            .finish_non_exhaustive()
    }
}

impl PlaybackClock {
    /// 暂停着、在 0 处。有音轨的视频等声音起来再走。
    pub(crate) fn new(awaits_audio: bool) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ClockState {
                origin: Duration::ZERO,
                running_since: None,
                speed: PlaybackSpeed::NORMAL,
                source: if awaits_audio {
                    ClockSource::AwaitingAudio
                } else {
                    ClockSource::Wall
                },
            }),
            resumed: Notify::new(),
        })
    }

    pub(crate) fn position(&self) -> Duration {
        self.lock().position(Instant::now())
    }

    /// 视频里走 `span` 这么长，墙钟上要多久（倍速放时更短）。
    fn wall_duration(&self, span: Duration) -> Duration {
        span.div_f64(self.lock().speed.factor())
    }

    pub(crate) fn is_running(&self) -> bool {
        self.lock().running_since.is_some()
    }

    pub(crate) fn pause(&self) {
        let mut state = self.lock();
        state.origin = state.position(Instant::now());
        state.running_since = None;
    }

    pub(crate) fn resume(&self) {
        {
            let mut state = self.lock();
            if state.running_since.is_some() {
                return;
            }
            state.running_since = Some(Instant::now());
        }
        self.resumed.notify_waiters();
    }

    /// 跳到 `position`，走着的接着走。有声音时声卡那边由调用方让播放器换流。
    pub(crate) fn seek(&self, position: Duration) {
        self.lock().rebase(position);
    }

    /// 声音起来了：从当前位置起跟着它走。
    pub(crate) fn follow_audio(&self, sound: Arc<PlaybackExchange>) {
        self.follow(ClockSource::Audio(sound));
    }

    /// 声音起不来（或放到一半坏了、先放完了）：从当前位置起按墙钟走，画面不跟着卡住。
    pub(crate) fn follow_wall(&self) {
        self.follow(ClockSource::Wall);
    }

    fn follow(&self, source: ClockSource) {
        let mut state = self.lock();
        let position = state.position(Instant::now());
        state.rebase(position);
        state.source = source;
    }

    /// 从当前位置起按 `speed` 走。只在开新的一段时调用：帧流按开段时的倍速定出帧率。
    pub(crate) fn set_speed(&self, speed: PlaybackSpeed) {
        let mut state = self.lock();
        let position = state.position(Instant::now());
        state.rebase(position);
        state.speed = speed;
    }

    /// 等到走到 `due`；暂停着就一直等。最多睡一小会儿就再看一眼：暂停、声音卡顿都能及时反应。
    pub(crate) async fn wait_until(&self, due: Duration) {
        loop {
            self.wait_until_running().await;
            let now = self.position();
            if now >= due {
                return;
            }
            tokio::time::sleep(self.wall_duration(due - now).min(MAX_WAIT_SLICE)).await;
        }
    }

    /// 跟着的声音还没放完（没有声音、声音坏了都算放完了）。
    pub(crate) fn sound_is_playing(&self) -> bool {
        match &self.lock().source {
            ClockSource::Audio(exchange) => !exchange.has_ended(Instant::now()),
            ClockSource::Wall | ClockSource::AwaitingAudio => false,
        }
    }

    /// 在走就立刻返回，暂停时等到继续。
    async fn wait_until_running(&self) {
        loop {
            let notified = self.resumed.notified();
            tokio::pin!(notified);
            // 先登记再查状态：查完到等待之间来的 resume 不会漏掉。
            notified.as_mut().enable();
            if self.is_running() {
                return;
            }
            notified.await;
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ClockState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_clock_runs_pauses_and_seeks() {
        let clock = PlaybackClock::new(false);
        assert_eq!(clock.position(), Duration::ZERO);
        assert!(!clock.is_running());

        clock.seek(Duration::from_secs(5));
        assert_eq!(clock.position(), Duration::from_secs(5));
        clock.resume();
        std::thread::sleep(Duration::from_millis(30));
        let running = clock.position();
        assert!(running >= Duration::from_millis(5030), "{running:?}");

        clock.pause();
        let paused = clock.position();
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(clock.position(), paused);
    }

    #[test]
    fn wall_clock_runs_at_the_playback_speed() {
        let clock = PlaybackClock::new(false);
        clock.seek(Duration::from_secs(5));
        clock.set_speed(PlaybackSpeed::STEPS[6]);
        clock.resume();
        std::thread::sleep(Duration::from_millis(40));
        let doubled = clock.position();
        assert!(doubled >= Duration::from_millis(5080), "{doubled:?}");

        assert_eq!(
            clock.wall_duration(Duration::from_millis(100)),
            Duration::from_millis(50)
        );
        // 换倍速不跳：从换的那一刻接着走。
        clock.pause();
        let paused = clock.position();
        clock.set_speed(PlaybackSpeed::NORMAL);
        assert_eq!(clock.position(), paused);
    }

    #[test]
    fn video_with_sound_waits_for_it_and_falls_back_to_the_wall_clock() {
        let clock = PlaybackClock::new(true);
        clock.seek(Duration::from_secs(2));
        clock.resume();
        std::thread::sleep(Duration::from_millis(20));
        // 声音还没起来：停着等。
        assert_eq!(clock.position(), Duration::from_secs(2));

        clock.follow_wall();
        std::thread::sleep(Duration::from_millis(20));
        assert!(clock.position() > Duration::from_secs(2));
    }

    /// 声卡一块一块地要（约 43 毫秒一次），报的「什么时候放出来」还带几毫秒毛刺：画面的时钟照样匀着走，
    /// 每 1/60 秒走一帧，不停不跳，和听到的差不出几毫秒。
    #[test]
    fn a_clock_following_sound_moves_evenly_whatever_the_card_reports() {
        const BLOCK: Duration = Duration::from_micros(42_667);
        const LATENCY: Duration = Duration::from_millis(85);
        let clock = PlaybackClock::new(true);
        clock.resume();
        let sound = Arc::new(PlaybackExchange::new());
        clock.follow_audio(Arc::clone(&sound));
        let start = Instant::now();
        let mut blocks = 0;
        let mut previous = Duration::ZERO;
        for refresh in 0..600 {
            let now = start + Duration::from_micros(16_667) * refresh;
            while start + BLOCK * blocks <= now {
                let jitter = Duration::from_micros(u64::from(blocks * 7919 % 6000));
                let handed = BLOCK * (blocks + 1);
                sound.hand_over(handed, start + handed + LATENCY + jitter);
                blocks += 1;
            }
            let position = clock.lock().position(now);
            let heard = (now - start).saturating_sub(LATENCY + Duration::from_millis(3));
            assert!(
                position.abs_diff(heard) < Duration::from_millis(6),
                "{refresh}"
            );
            // 声音放出来以后（前面是等它）。
            if refresh > 12 {
                let step = position - previous;
                assert!(step.abs_diff(Duration::from_micros(16_667)) < Duration::from_millis(1));
            }
            previous = position;
        }
        // 声音断了：停在断的地方等。
        let last = clock.lock().position(start + Duration::from_secs(30));
        assert_eq!(last, BLOCK * blocks);
    }

    #[tokio::test]
    async fn waiting_for_resume_wakes_when_resumed() {
        let clock = PlaybackClock::new(false);
        let waiter = {
            let clock = Arc::clone(&clock);
            tokio::spawn(async move { clock.wait_until_running().await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(!waiter.is_finished());
        clock.resume();
        tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("woke up")
            .expect("task");
    }
}
