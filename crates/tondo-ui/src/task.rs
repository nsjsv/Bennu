//! 应用交回给外壳的活：后台要跑的（跑完交回一条或几条消息），和要窗口做的事（`R`，应用自己定有哪些）。语义照
//! iced 的 `Task`（`iced_runtime`），同名同义：`none`、`batch`、`perform`、`then`、`chain`……。框架不跑它：
//! 外壳按自己的线程模型把它跑起来（通常放进异步运行时，一步步经 [`crate::Handle`] 交回界面线程）。

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use futures::future::{self, AbortHandle, FutureExt};
use futures::stream::{self, BoxStream, Stream, StreamExt};

/// 活里的一步：交回一条消息，或者要外壳做一件事。
pub enum Action<T, R> {
    Output(T),
    Request(R),
}

#[must_use = "交回外壳才会跑：一般是 `update` 的返回值"]
pub struct Task<T, R> {
    stream: Option<BoxStream<'static, Action<T, R>>>,
    /// 有几件活（测试看「这一下有没有活」）。
    units: usize,
}

impl<T: Send + 'static, R: Send + 'static> Task<T, R> {
    pub fn none() -> Self {
        Self {
            stream: None,
            units: 0,
        }
    }

    pub fn done(value: T) -> Self {
        Self::future(future::ready(value))
    }

    pub fn perform<A: Send + 'static>(
        future: impl Future<Output = A> + Send + 'static,
        f: impl FnOnce(A) -> T + Send + 'static,
    ) -> Self {
        Self::future(future.map(f))
    }

    pub fn run<A>(
        stream: impl Stream<Item = A> + Send + 'static,
        f: impl Fn(A) -> T + Send + 'static,
    ) -> Self {
        Self::stream(stream.map(f))
    }

    pub fn future(future: impl Future<Output = T> + Send + 'static) -> Self {
        Self::stream(stream::once(future))
    }

    /// 和 iced 一样先让一次：建活的那一下不在调用者的栈上同步跑起流来。
    pub fn stream(stream: impl Stream<Item = T> + Send + 'static) -> Self {
        Self {
            stream: Some(
                stream::once(YieldOnce(false))
                    .filter_map(|()| future::ready(None))
                    .chain(stream.map(Action::Output))
                    .boxed(),
            ),
            units: 1,
        }
    }

    /// 要外壳做一件事。
    pub fn request(request: R) -> Self {
        Self {
            stream: Some(stream::once(future::ready(Action::Request(request))).boxed()),
            units: 1,
        }
    }

    pub fn batch(tasks: impl IntoIterator<Item = Self>) -> Self {
        let mut all = stream::SelectAll::new();
        let mut units = 0;
        for task in tasks {
            all.extend(task.stream);
            units += task.units;
        }
        Self {
            stream: Some(all.boxed()),
            units,
        }
    }

    pub fn map<O: Send + 'static>(self, mut f: impl FnMut(T) -> O + Send + 'static) -> Task<O, R> {
        self.then(move |output| Task::done(f(output)))
    }

    /// 每交回一条消息，接着跑 `f` 给的活。
    pub fn then<O: Send + 'static>(
        self,
        mut f: impl FnMut(T) -> Task<O, R> + Send + 'static,
    ) -> Task<O, R> {
        Task {
            stream: self.stream.map(|stream| {
                stream
                    .flat_map(move |action| match action {
                        Action::Output(output) => {
                            f(output).stream.unwrap_or_else(|| stream::empty().boxed())
                        }
                        Action::Request(request) => {
                            stream::once(future::ready(Action::Request(request))).boxed()
                        }
                    })
                    .boxed()
            }),
            units: self.units,
        }
    }

    /// 嵌在别的应用里时（预览在主窗口里），把要窗口做的事换成宿主的说法。
    pub fn map_request<Q: Send + 'static>(self, f: impl Fn(R) -> Q + Send + 'static) -> Task<T, Q> {
        Task {
            stream: self.stream.map(|stream| {
                stream
                    .map(move |action| match action {
                        Action::Output(output) => Action::Output(output),
                        Action::Request(request) => Action::Request(f(request)),
                    })
                    .boxed()
            }),
            units: self.units,
        }
    }

    /// 这件活整个做完再做 `next`。
    pub fn chain(self, next: Self) -> Self {
        let units = self.units + next.units;
        let stream = match (self.stream, next.stream) {
            (None, second) => second,
            (first, None) => first,
            (Some(first), Some(second)) => Some(first.chain(second).boxed()),
        };
        Self { stream, units }
    }

    /// 一串已经排好的步骤原样做成活（[`Task::into_stream`] 倒过来）：不像 [`Task::stream`] 那样先让一次，接别的
    /// 界面库交回的活时它们的先后不变。
    pub fn from_actions(actions: impl Stream<Item = Action<T, R>> + Send + 'static) -> Self {
        Self {
            stream: Some(actions.boxed()),
            units: 1,
        }
    }

    /// 外壳自己跑：一步步交出来，按顺序做。
    pub fn into_stream(self) -> Option<BoxStream<'static, Action<T, R>>> {
        self.stream
    }

    pub fn discard<O: Send + 'static>(self) -> Task<O, R> {
        self.then(|_| Task::none())
    }

    /// 能停下的活：交回的 [`AbortOnDrop`] 丢掉时它就停，后面的步骤不再交回（换了内容、关了预览时丢掉旧的加载）。
    pub fn abortable(self) -> (Self, AbortOnDrop) {
        let (handle, registration) = AbortHandle::new_pair();
        let task = Self {
            stream: self
                .stream
                .map(|stream| stream::Abortable::new(stream, registration).boxed()),
            units: self.units,
        };
        (
            task,
            AbortOnDrop {
                _stop: Arc::new(StopWhenDropped(handle)),
            },
        )
    }

    pub fn units(&self) -> usize {
        self.units
    }
}

impl<T: Send + 'static, R: Send + 'static> Default for Task<T, R> {
    fn default() -> Self {
        Self::none()
    }
}

impl<T, R> std::fmt::Debug for Task<T, R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Task")
            .field("units", &self.units)
            .finish()
    }
}

/// 拿着它活就接着跑，所有拷贝都丢掉了就停（[`Task::abortable`]）。
#[derive(Debug, Clone)]
pub struct AbortOnDrop {
    _stop: Arc<StopWhenDropped>,
}

#[derive(Debug)]
struct StopWhenDropped(AbortHandle);

impl Drop for StopWhenDropped {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl<T: Send + 'static, R: Send + 'static> Task<Option<T>, R> {
    /// 交回 `Some` 时接着跑 `f` 给的活，`None` 就到此为止。
    pub fn and_then<A: Send + 'static>(
        self,
        f: impl Fn(T) -> Task<A, R> + Send + 'static,
    ) -> Task<A, R> {
        self.then(move |option| option.map_or_else(Task::none, &f))
    }
}

/// 头一次被查时说还没好并要求再查一次，第二次就好了。
struct YieldOnce(bool);

impl Future for YieldOnce {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            return Poll::Ready(());
        }
        self.0 = true;
        context.waker().wake_by_ref();
        Poll::Pending
    }
}
