//! 应用要一直听着的东西（文件变化、播放节拍、解码出来的帧）：每次状态变了重新描述一遍，宿主按「是不是同一条」
//! 决定哪些接着跑、哪些新开、哪些停掉。语义照 iced 的 Subscription（`run`、`run_with`、`batch`、`map`、`with`
//! 同名同义）；只描述流，不带运行时：宿主拿 [`Subscription::into_streams`] 放进自己的执行器跑。

use std::any::TypeId;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use futures::stream::{BoxStream, Stream, StreamExt};

/// 开一条流（同一条要重开时再调一次）。
pub type StreamStarter<T> = Arc<dyn Fn() -> BoxStream<'static, T> + Send + Sync>;

pub struct Subscription<T> {
    streams: Vec<(u64, StreamStarter<T>)>,
}

impl<T: Send + 'static> Subscription<T> {
    pub fn none() -> Self {
        Self {
            streams: Vec::new(),
        }
    }

    pub fn batch(subscriptions: impl IntoIterator<Item = Self>) -> Self {
        Self {
            streams: subscriptions
                .into_iter()
                .flat_map(|subscription| subscription.streams)
                .collect(),
        }
    }

    pub fn run<S>(builder: fn() -> S) -> Self
    where
        S: Stream<Item = T> + Send + 'static,
    {
        Self::run_with(builder, |builder| builder())
    }

    /// `data` 和 `builder` 一起认是不是同一条：`data` 变了（换了文件、换了一段）就停掉旧的、开新的。
    pub fn run_with<D, S>(data: D, builder: fn(&D) -> S) -> Self
    where
        D: Hash + Send + Sync + 'static,
        S: Stream<Item = T> + Send + 'static,
    {
        let mut hasher = DefaultHasher::new();
        TypeId::of::<D>().hash(&mut hasher);
        TypeId::of::<T>().hash(&mut hasher);
        (builder as usize).hash(&mut hasher);
        data.hash(&mut hasher);
        Self {
            streams: vec![(
                hasher.finish(),
                Arc::new(move || builder(&data).boxed()) as StreamStarter<T>,
            )],
        }
    }

    pub fn map<A, F>(self, f: F) -> Subscription<A>
    where
        A: Send + 'static,
        F: Fn(T) -> A + Send + Sync + Clone + 'static,
    {
        Subscription {
            streams: self
                .streams
                .into_iter()
                .map(|(identity, start)| {
                    let f = f.clone();
                    (
                        mixed(identity, TypeId::of::<F>()),
                        Arc::new(move || start().map(f.clone()).boxed()) as StreamStarter<A>,
                    )
                })
                .collect(),
        }
    }

    /// 每一条交回的都带上 `value`；`value` 也算在「是不是同一条」里。
    pub fn with<A>(self, value: A) -> Subscription<(A, T)>
    where
        A: Hash + Clone + Send + Sync + 'static,
    {
        Subscription {
            streams: self
                .streams
                .into_iter()
                .map(|(identity, start)| {
                    let value = value.clone();
                    let mixed = mixed(identity, &value);
                    (
                        mixed,
                        Arc::new(move || {
                            let value = value.clone();
                            start().map(move |item| (value.clone(), item)).boxed()
                        }) as StreamStarter<(A, T)>,
                    )
                })
                .collect(),
        }
    }

    /// 宿主自己跑：每条流和认它的编号。
    pub fn into_streams(self) -> Vec<(u64, StreamStarter<T>)> {
        self.streams
    }
}

fn mixed(identity: u64, extra: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    identity.hash(&mut hasher);
    extra.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use futures::stream;

    use super::Subscription;

    fn numbers(start: &u32) -> impl futures::Stream<Item = u32> + use<> {
        stream::iter([*start, *start + 1])
    }

    fn identities(subscription: Subscription<u32>) -> Vec<u64> {
        subscription
            .into_streams()
            .into_iter()
            .map(|(identity, _)| identity)
            .collect()
    }

    #[test]
    fn the_same_data_and_builder_is_the_same_stream() {
        assert_eq!(
            identities(Subscription::run_with(1, numbers)),
            identities(Subscription::run_with(1, numbers))
        );
        assert_ne!(
            identities(Subscription::run_with(1, numbers)),
            identities(Subscription::run_with(2, numbers)),
            "换了数据是新的一条"
        );
    }

    #[test]
    fn a_mapped_stream_turns_each_item() {
        let streams = Subscription::run_with(5, numbers)
            .map(|value| value * 10)
            .into_streams();
        assert_eq!(streams.len(), 1);
        let items: Vec<u32> =
            futures::executor::block_on(futures::StreamExt::collect((streams[0].1)()));
        assert_eq!(items, [50, 60]);
    }
}
