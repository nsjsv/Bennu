//! 同时在解的图最多占这么多内存：worker 里的整图解码，加上解码用的外部进程（ffmpeg、
//! ffmpegthumbnailer）。缩略图几路并行、预览也在解时，几张大图一起整解、几个 ffmpeg 一起跑会把
//! 内存顶到几百 MB；占不到位置的等前面的解完。

use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::protocol::WHOLE_DECODE_BUDGET_BYTES;

/// 一个解码用的外部进程按这么多算：同时只跑一个，旁边还能整解 16 MB 以内的图。单线程的 ffmpeg
/// 出一张 1080p 视频的缩略图实测私有内存 43 MB，ffmpegthumbnailer 30 MB。
pub const DECODER_PROCESS_BYTES: u64 = 48 << 20;

/// 预算按 KiB 记：信号量的许可数是 u32。
const UNIT: u64 = 1024;

pub struct MemoryBudget {
    units: Arc<Semaphore>,
}

/// 占着的这部分预算，丢掉时还回去。
pub struct MemoryReservation {
    _permit: OwnedSemaphorePermit,
}

impl Default for MemoryBudget {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryBudget {
    pub fn new() -> Self {
        Self {
            units: Arc::new(Semaphore::new(total_units() as usize)),
        }
    }

    /// 占 `bytes`；比整个预算还大的（放大预览时解原图、没法边读边缩的大图）占满整个预算，独自解。
    pub async fn reserve(&self, bytes: u64) -> MemoryReservation {
        let permit = Arc::clone(&self.units)
            .acquire_many_owned(units_for(bytes))
            .await
            .expect("the decode budget is never closed");
        MemoryReservation { _permit: permit }
    }

    /// 已经占着 `held` 的再要 `bytes`，等得到吗：合起来超过整个预算的永远等不到（自己占着的不会还），
    /// 排在它后面的也全跟着卡死。
    pub(crate) fn can_ever_grant(&self, held: &[MemoryReservation], bytes: u64) -> bool {
        let held: u64 = held
            .iter()
            .map(|reservation| reservation._permit.num_permits() as u64)
            .sum();
        held + u64::from(units_for(bytes)) <= total_units()
    }
}

fn units_for(bytes: u64) -> u32 {
    bytes.div_ceil(UNIT).clamp(1, total_units()) as u32
}

fn total_units() -> u64 {
    WHOLE_DECODE_BUDGET_BYTES / UNIT
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn whole_decodes_wait_for_room_in_the_shared_budget() {
        let budget = Arc::new(MemoryBudget::new());
        let full = budget.reserve(WHOLE_DECODE_BUDGET_BYTES).await;
        let waiter = tokio::spawn({
            let budget = Arc::clone(&budget);
            async move {
                let _small = budget.reserve(1).await;
            }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiter.is_finished(), "the budget is full");
        drop(full);
        tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("room came back")
            .expect("waiter");
    }

    #[tokio::test]
    async fn requests_larger_than_the_budget_take_all_of_it() {
        let budget = MemoryBudget::new();
        let huge = budget.reserve(10 * WHOLE_DECODE_BUDGET_BYTES).await;
        drop(huge);
        let _again = tokio::time::timeout(Duration::from_secs(1), budget.reserve(1))
            .await
            .expect("an oversized request must not wait forever");
    }
}
