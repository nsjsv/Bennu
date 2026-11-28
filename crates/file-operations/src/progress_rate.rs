//! 任务行上的速度和剩余时间。
//!
//! 只看最近一段（`RATE_WINDOW`）的进度：突发和短暂停顿都被摊平，又不会被很久以前的快慢拖住。
//! 刚开始的几秒（`ETA_WARMUP`）样本太少、剩余时间会乱跳，不给；暂停之后从头量，停着的那段不算进去。

use std::collections::VecDeque;
use std::time::{Duration, Instant};

const RATE_WINDOW: Duration = Duration::from_secs(5);
/// 窗口短于这个时速度不可信（两三条进度消息之间的抖动）。
const MIN_RATE_SPAN: Duration = Duration::from_secs(1);
const ETA_WARMUP: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy)]
struct RateSample {
    at: Instant,
    /// 已传字节；任务没有字节数时为 `None`。
    bytes: Option<u64>,
    /// 进度条的比例；没有可信比例时为 `None`。
    fraction: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct ProgressRate {
    /// 最老的一条是窗口左边界之外的最后一条：用它当起点，窗口才总有完整的长度。
    samples: VecDeque<RateSample>,
    /// 这一段（开始或上次继续以来）第一条样本的时刻。
    measuring_since: Option<Instant>,
}

impl ProgressRate {
    pub fn observe(&mut self, at: Instant, bytes: Option<u64>, fraction: Option<f32>) {
        self.measuring_since.get_or_insert(at);
        self.samples.push_back(RateSample {
            at,
            bytes,
            fraction,
        });
        while self.samples.len() > 2 && at.duration_since(self.samples[1].at) >= RATE_WINDOW {
            self.samples.pop_front();
        }
    }

    /// 暂停后继续：从头量。
    pub fn restart(&mut self) {
        *self = Self::default();
    }

    pub fn bytes_per_second(&self) -> Option<u64> {
        let (first, last, span) = self.window()?;
        let moved = last.bytes?.checked_sub(first.bytes?)?;
        Some((moved as f64 / span.as_secs_f64()) as u64)
    }

    /// 按进度条的比例推算：全是小文件时字节速度说明不了还要多久。
    pub fn remaining(&self) -> Option<Duration> {
        let (first, last, span) = self.window()?;
        if last.at.duration_since(self.measuring_since?) < ETA_WARMUP {
            return None;
        }
        let (start, end) = (first.fraction?, last.fraction?);
        let per_second = (end - start) / span.as_secs_f32();
        if per_second <= 0.0 {
            return None;
        }
        Some(Duration::from_secs_f32((1.0 - end).max(0.0) / per_second))
    }

    fn window(&self) -> Option<(RateSample, RateSample, Duration)> {
        let (first, last) = (*self.samples.front()?, *self.samples.back()?);
        let span = last.at.duration_since(first.at);
        (span >= MIN_RATE_SPAN).then_some((first, last, span))
    }
}

#[cfg(test)]
#[path = "progress_rate_tests.rs"]
mod tests;
