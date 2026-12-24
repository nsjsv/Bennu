//! 后台跑一段异步代码，边跑边往外交结果。

use futures::channel::mpsc;
use futures::stream::{self, Stream, StreamExt};

/// 跑 `f`，它往拿到的发送端写的每一条都从返回的流里出来；`f` 跑完、发送端都丢了时流结束。`size` 是发送端
/// 最多先存几条（满了 `send` 等着）。
pub fn channel<T>(size: usize, f: impl AsyncFnOnce(mpsc::Sender<T>)) -> impl Stream<Item = T> {
    let (sender, receiver) = mpsc::channel(size);
    let runner = stream::once(f(sender)).filter_map(|()| async { None });
    stream::select(receiver, runner)
}

#[cfg(test)]
mod tests {
    use futures::executor::block_on;
    use futures::{SinkExt, StreamExt};

    use super::channel;

    #[test]
    fn everything_sent_comes_out_in_order_and_the_stream_ends() {
        let items: Vec<u32> = block_on(
            channel(1, async |mut output| {
                for item in 0..5 {
                    output.send(item).await.expect("receiver alive");
                }
            })
            .collect(),
        );
        assert_eq!(items, [0, 1, 2, 3, 4]);
    }
}
