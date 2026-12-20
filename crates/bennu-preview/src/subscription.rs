//! 预览要一直听着的（播放节拍、解码出来的帧、文件变化）用 Tondo 的 [`tondo_ui::Subscription`] 描述：不靠哪个框架的
//! 运行时，Tondo 主窗口直接放进自己的 tokio 跑；iced 宿主（文件选择门户）经 [`into_iced`] 换成 iced 的订阅。iced
//! 删掉时 `into_iced` 一起删。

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

