//! 预览要一直听着的（播放节拍、解码出来的帧、文件变化）用 Tondo 的 [`tondo_ui::Subscription`] 描述：不靠哪个框架的
//! 运行时，Tondo 主窗口直接放进自己的 tokio 跑；iced 宿主（文件选择门户）经 [`into_iced`] 换成 iced 的订阅。iced
//! 删掉时 `into_iced` 一起删。

use std::hash::Hash;
use std::time::{Duration, Instant};

use futures::stream::{self, BoxStream};
use tondo_ui::subscription::StreamStarter;
use tondo_ui::Subscription;

/// 每隔 `period` 交回一次当时的时刻。
pub fn every(period: Duration) -> Subscription<Instant> {
    Subscription::run_with(period, |period| {
        let period = *period;
        stream::unfold(Instant::now() + period, move |next| async move {
            tokio::time::sleep_until(next.into()).await;
            Some((Instant::now(), next + period))
        })
    })
}

/// iced 宿主跑它：每条流交给 iced 时按认它的编号认。
pub fn into_iced<T: Send + 'static>(subscription: Subscription<T>) -> iced::Subscription<T> {
    iced::Subscription::batch(
        subscription
            .into_streams()
            .into_iter()
            .map(|(identity, start)| {
                iced::advanced::subscription::from_recipe(IcedRecipe { identity, start })
            }),
    )
}

struct IcedRecipe<T> {
    identity: u64,
    start: StreamStarter<T>,
}

impl<T: 'static> iced::advanced::subscription::Recipe for IcedRecipe<T> {
    type Output = T;

    fn hash(&self, state: &mut iced::advanced::subscription::Hasher) {
        self.identity.hash(state);
    }

    fn stream(
        self: Box<Self>,
        _input: iced::advanced::subscription::EventStream,
    ) -> BoxStream<'static, T> {
        (self.start)()
    }
}
