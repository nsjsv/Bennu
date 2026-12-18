//! 主窗口的状态机交回给外壳的活：后台要跑的（跑完是一条或几条消息），和要窗口做的事。语义照 iced 的 Task，
//! 同名同义（`none`、`batch`、`perform`、`then`、`chain`……），但不靠 iced 的运行时：外壳（现在是 iced，主窗口搬到
//! Tondo 以后是 Tondo）各自把它跑起来。见 `.trellis/tasks/12-17-tondo-main-window/design.md` 阶段 1。

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use futures::channel::oneshot;
use futures::future::{self, FutureExt};
use futures::stream::{self, BoxStream, Stream, StreamExt};

use crate::ui_request::{ClipboardTarget, TextFocus, UiRequest};

/// 活里的一步：交回一条消息，或者要外壳做一件事。
pub(crate) enum Action<T> {
    Output(T),
    Ui(UiRequest),
    /// 还是 iced 说法的事（聚焦、滚动、窗口、剪贴板），和 iced 画的预览交回来的活；阶段 1 后面几步换成自己的说法。
    Iced(iced_runtime::Action<Infallible>),
}

#[must_use = "交回外壳才会跑：一般是 `update` 的返回值"]
pub(crate) struct Task<T> {
    stream: Option<BoxStream<'static, Action<T>>>,
    /// 有几件活（测试看「这一下有没有活」）。
    units: usize,
}

impl<T: Send + 'static> Task<T> {
    pub(crate) fn none() -> Self {
        Self {
            stream: None,
            units: 0,
        }
    }

    pub(crate) fn done(value: T) -> Self {
        Self::future(future::ready(value))
    }

    pub(crate) fn perform<A: Send + 'static>(
        future: impl Future<Output = A> + Send + 'static,
        f: impl FnOnce(A) -> T + Send + 'static,
    ) -> Self {
        Self::future(future.map(f))
    }

    pub(crate) fn run<A>(
        stream: impl Stream<Item = A> + Send + 'static,
        f: impl Fn(A) -> T + Send + 'static,
    ) -> Self {
        Self::stream(stream.map(f))
    }

    pub(crate) fn future(future: impl Future<Output = T> + Send + 'static) -> Self {
        Self::stream(stream::once(future))
    }

    /// 和 iced 一样先让一次：建活的那一下不在调用者的栈上同步跑起流来。
    pub(crate) fn stream(stream: impl Stream<Item = T> + Send + 'static) -> Self {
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

    /// 要窗口做一件事（聚焦、滚动、剪贴板……）。
    pub(crate) fn ui(request: UiRequest) -> Self {
        Self {
            stream: Some(stream::once(future::ready(Action::Ui(request))).boxed()),
            units: 1,
        }
    }

    pub(crate) fn write_clipboard(target: ClipboardTarget, text: String) -> Self {
        Self::ui(UiRequest::WriteClipboard { target, text })
    }

    /// 读剪贴板（或主选区），读到的字交给 `f`。
    pub(crate) fn read_clipboard(
        target: ClipboardTarget,
        f: impl FnOnce(Option<String>) -> T + Send + 'static,
    ) -> Self {
        let (reply, answer) = oneshot::channel();
        Self::ui(UiRequest::ReadClipboard { target, reply })
            .chain(Self::future(async move { f(answer.await.ok().flatten()) }))
    }

    /// 问窗口哪个文字控件拿着焦点，`f` 照它定交回什么（`None` 什么都不交）。窗口没答（外壳在退出）就
    /// 什么都不交：那时按的键也没人要了。
    pub(crate) fn read_text_focus(f: impl FnOnce(TextFocus) -> Option<T> + Send + 'static) -> Self {
        let (reply, answer) = oneshot::channel();
        Self::ui(UiRequest::ReadTextFocus(reply))
            .chain(Task::future(async move { answer.await.ok().and_then(f) }).and_then(Task::done))
    }

    pub(crate) fn batch(tasks: impl IntoIterator<Item = Self>) -> Self {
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

    pub(crate) fn map<O: Send + 'static>(
        self,
        mut f: impl FnMut(T) -> O + Send + 'static,
    ) -> Task<O> {
        self.then(move |output| Task::done(f(output)))
    }

    /// 每交回一条消息，接着跑 `f` 给的活。
    pub(crate) fn then<O: Send + 'static>(
        self,
        mut f: impl FnMut(T) -> Task<O> + Send + 'static,
    ) -> Task<O> {
        Task {
            stream: self.stream.map(|stream| {
                stream
                    .flat_map(move |action| match action {
                        Action::Output(output) => {
                            f(output).stream.unwrap_or_else(|| stream::empty().boxed())
                        }
                        Action::Ui(request) => {
                            stream::once(future::ready(Action::Ui(request))).boxed()
                        }
                        Action::Iced(action) => {
                            stream::once(future::ready(Action::Iced(action))).boxed()
                        }
                    })
                    .boxed()
            }),
            units: self.units,
        }
    }

    /// 这件活整个做完再做 `next`。
    pub(crate) fn chain(self, next: Self) -> Self {
        let units = self.units + next.units;
        let stream = match (self.stream, next.stream) {
            (None, second) => second,
            (first, None) => first,
            (Some(first), Some(second)) => Some(first.chain(second).boxed()),
        };
        Self { stream, units }
    }

    /// 外壳自己跑：一步步交出来，按顺序做。
    pub(crate) fn into_stream(self) -> Option<BoxStream<'static, Action<T>>> {
        self.stream
    }

    pub(crate) fn discard<O: Send + 'static>(self) -> Task<O> {
        self.then(|_| Task::none())
    }

    #[cfg(test)]
    pub(crate) fn units(&self) -> usize {
        self.units
    }

    /// iced 说法的活（聚焦、窗口、剪贴板这些操作，预览交回来的活）原样带上。
    pub(crate) fn iced(task: iced::Task<T>) -> Self {
        let units = task.units();
        Self {
            stream: iced_runtime::task::into_stream(task)
                .map(|stream| stream.map(from_iced).boxed()),
            units,
        }
    }

    /// iced 外壳跑它：按顺序一步步翻成 iced 的活。
    pub(crate) fn into_iced(self) -> iced::Task<T> {
        let Some(stream) = self.stream else {
            return iced::Task::none();
        };
        iced::Task::stream(stream).then(|action| match action {
            Action::Output(output) => iced::Task::done(output),
            Action::Ui(request) => crate::app::ui_request_into_iced(request),
            Action::Iced(action) => iced_runtime::task::effect(action),
        })
    }
}

impl<T: Send + 'static> Task<Option<T>> {
    /// 交回 `Some` 时接着跑 `f` 给的活，`None` 就到此为止。
    pub(crate) fn and_then<A: Send + 'static>(
        self,
        f: impl Fn(T) -> Task<A> + Send + 'static,
    ) -> Task<A> {
        self.then(move |option| option.map_or_else(Task::none, &f))
    }
}

/// 测试里一步步看这件活要做什么：先翻成 iced 的活再拆开，和 iced 外壳跑的一样。
#[cfg(test)]
pub(crate) fn into_iced_stream<T: Send + 'static>(
    task: Task<T>,
) -> Option<BoxStream<'static, iced_runtime::Action<T>>> {
    iced_runtime::task::into_stream(task.into_iced())
}

/// iced 的一步换成自己的：交回的消息照旧，别的操作换成不带消息类型的，放进 [`Action::Iced`]（iced 自己的这个
/// 转换不公开）。
fn from_iced<T>(action: iced_runtime::Action<T>) -> Action<T> {
    use iced_runtime::Action as Iced;
    Action::Iced(match action {
        Iced::Output(output) => return Action::Output(output),
        Iced::LoadFont { bytes, channel } => Iced::LoadFont { bytes, channel },
        Iced::Widget(operation) => Iced::Widget(operation),
        Iced::Clipboard(action) => Iced::Clipboard(action),
        Iced::Window(action) => Iced::Window(action),
        Iced::System(action) => Iced::System(action),
        Iced::Image(action) => Iced::Image(action),
        Iced::Reload => Iced::Reload,
        Iced::Exit => Iced::Exit,
    })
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
