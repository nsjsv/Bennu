//! 主窗口的状态机要一直听着的东西（服务事件、目录变化、定时）：每次状态变了重新描述一遍，外壳按「是不是同
//! 一条」决定哪些接着跑、哪些新开、哪些停掉。语义照 iced 的 Subscription（`run`、`run_with`、`batch`、`map`、
//! `with` 同名同义），但不靠 iced 的运行时。见 `.trellis/tasks/12-17-tondo-main-window/design.md` 阶段 1。

use std::any::TypeId;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::stream::{self, BoxStream, Stream, StreamExt};

/// 开一条流（同一条要重开时再调一次）。
pub(crate) type StreamStarter<T> = Arc<dyn Fn() -> BoxStream<'static, T> + Send + Sync>;

pub(crate) struct Subscription<T> {
    recipes: Vec<Recipe<T>>,
}

enum Recipe<T> {
    /// 一条流：`identity` 一样就是同一条，外壳不重开。
    Stream {
        identity: u64,
        start: StreamStarter<T>,
    },
}

impl<T: Send + 'static> Subscription<T> {
    pub(crate) fn none() -> Self {
        Self {
            recipes: Vec::new(),
        }
    }

    pub(crate) fn batch(subscriptions: impl IntoIterator<Item = Self>) -> Self {
        Self {
            recipes: subscriptions
                .into_iter()
                .flat_map(|subscription| subscription.recipes)
                .collect(),
        }
    }

    pub(crate) fn run<S>(builder: fn() -> S) -> Self
    where
        S: Stream<Item = T> + Send + 'static,
    {
        Self::run_with(builder, |builder| builder())
    }

    /// `data` 和 `builder` 一起认是不是同一条：`data` 变了（换了目录、服务换了代）就停掉旧的、开新的。
    pub(crate) fn run_with<D, S>(data: D, builder: fn(&D) -> S) -> Self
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
            recipes: vec![Recipe::Stream {
                identity: hasher.finish(),
                start: Arc::new(move || builder(&data).boxed()),
            }],
        }
    }

    pub(crate) fn map<A, F>(self, f: F) -> Subscription<A>
    where
        A: Send + 'static,
        F: Fn(T) -> A + Send + Sync + Clone + 'static,
    {
        Subscription {
            recipes: self
                .recipes
                .into_iter()
                .map(|recipe| match recipe {
                    Recipe::Stream { identity, start } => {
                        let f = f.clone();
                        Recipe::Stream {
                            identity: mixed(identity, TypeId::of::<F>()),
                            start: Arc::new(move || start().map(f.clone()).boxed()),
                        }
                    }
                })
                .collect(),
        }
    }

    /// 每一条交回的都带上 `value`；`value` 也算在「是不是同一条」里。
    pub(crate) fn with<A>(self, value: A) -> Subscription<(A, T)>
    where
        A: Hash + Clone + Send + Sync + 'static,
    {
        Subscription {
            recipes: self
                .recipes
                .into_iter()
                .map(|recipe| match recipe {
                    Recipe::Stream { identity, start } => {
                        let value = value.clone();
                        Recipe::Stream {
                            identity: mixed(identity, &value),
                            start: Arc::new(move || {
                                let value = value.clone();
                                start().map(move |item| (value.clone(), item)).boxed()
                            }),
                        }
                    }
                })
                .collect(),
        }
    }

    /// 外壳自己跑：每条流和认它的编号。
    pub(crate) fn into_streams(self) -> Vec<(u64, StreamStarter<T>)> {
        self.recipes
            .into_iter()
            .map(|recipe| match recipe {
                Recipe::Stream { identity, start } => (identity, start),
            })
            .collect()
    }

    /// Tondo 说法的（预览要听的）：每条流原样带上。
    pub(crate) fn tondo(subscription: tondo_ui::Subscription<T>) -> Self {
        Self {
            recipes: subscription
                .into_streams()
                .into_iter()
                .map(|(identity, start)| Recipe::Stream { identity, start })
                .collect(),
        }
    }

}

impl Subscription<Instant> {
    /// 每隔 `period` 交回一次当时的时刻。
    pub(crate) fn every(period: Duration) -> Self {
        Self::run_with(period, |period| {
            let period = *period;
            stream::unfold(Instant::now() + period, move |next| async move {
                tokio::time::sleep_until(next.into()).await;
                Some((Instant::now(), next + period))
            })
        })
    }
}

fn mixed(identity: u64, extra: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    identity.hash(&mut hasher);
    extra.hash(&mut hasher);
    hasher.finish()
}

