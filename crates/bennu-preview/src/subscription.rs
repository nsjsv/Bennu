//! 预览要一直听着的（播放节拍、解码出来的帧、文件变化）用 [`tondo_ui::Subscription`] 描述，宿主放进自己的 tokio 跑。

use std::time::{Duration, Instant};

use futures::stream::{self};
use tondo_ui::Subscription;

/// 每隔 `period` 交回一次当时的时刻。
pub(crate) fn every(period: Duration) -> Subscription<Instant> {
    Subscription::run_with(period, |period| {
        let period = *period;
        stream::unfold(Instant::now() + period, move |next| async move {
            tokio::time::sleep_until(next.into()).await;
            Some((Instant::now(), next + period))
        })
    })
}
