//! 主窗口的状态机交回给外壳的活：Tondo 的 [`tondo_ui::Task`]，要窗口做的事是 [`UiRequest`]。外壳（现在是 iced，主窗口
//! 搬到 Tondo 以后是 Tondo）各自把它跑起来。见 `.trellis/tasks/12-17-tondo-main-window/design.md` 阶段 1。

use std::convert::Infallible;

use futures::channel::oneshot;
use futures::stream::StreamExt;

use crate::ui_request::{ClipboardTarget, TextFocus, UiRequest};

pub(crate) type Task<T> = tondo_ui::Task<T, UiRequest>;
pub(crate) type Action<T> = tondo_ui::task::Action<T, UiRequest>;

/// 主窗口说法的活：要窗口做的那几样，和 iced 那头的进出。`Task::ui(..)` 这样调，要把它 `use` 进来。
pub(crate) trait UiTask<T>: Sized {
    /// 要窗口做一件事（聚焦、滚动、剪贴板……）。
    fn ui(request: UiRequest) -> Self;
    fn write_clipboard(target: ClipboardTarget, text: String) -> Self;
    /// 读剪贴板（或主选区），读到的字交给 `f`。
    fn read_clipboard(
        target: ClipboardTarget,
        f: impl FnOnce(Option<String>) -> T + Send + 'static,
    ) -> Self;
    /// 问窗口哪个文字控件拿着焦点，`f` 照它定交回什么（`None` 什么都不交）。窗口没答（外壳在退出）就
    /// 什么都不交：那时按的键也没人要了。
    fn read_text_focus(f: impl FnOnce(TextFocus) -> Option<T> + Send + 'static) -> Self;
    /// iced 说法的活（窗口操作，预览交回来的活）原样带上。
    fn iced(task: iced::Task<T>) -> Self;
    /// iced 外壳跑它：按顺序一步步翻成 iced 的活。
    fn into_iced(self) -> iced::Task<T>;
}

impl<T: Send + 'static> UiTask<T> for Task<T> {
    fn ui(request: UiRequest) -> Self {
        Task::request(request)
    }

    fn write_clipboard(target: ClipboardTarget, text: String) -> Self {
        Self::ui(UiRequest::WriteClipboard { target, text })
    }

    fn read_clipboard(
        target: ClipboardTarget,
        f: impl FnOnce(Option<String>) -> T + Send + 'static,
    ) -> Self {
        let (reply, answer) = oneshot::channel();
        Self::ui(UiRequest::ReadClipboard { target, reply })
            .chain(Self::future(async move { f(answer.await.ok().flatten()) }))
    }

    fn read_text_focus(f: impl FnOnce(TextFocus) -> Option<T> + Send + 'static) -> Self {
        let (reply, answer) = oneshot::channel();
        Self::ui(UiRequest::ReadTextFocus(reply))
            .chain(Task::future(async move { answer.await.ok().and_then(f) }).and_then(Task::done))
    }

    fn iced(task: iced::Task<T>) -> Self {
        let Some(stream) = iced_runtime::task::into_stream(task) else {
            return Task::none();
        };
        Task::from_actions(stream.map(|action| match IcedStep::from(action) {
            IcedStep::Output(output) => Action::Output(output),
            IcedStep::Effect(effect) => Action::Request(UiRequest::Iced(effect)),
        }))
    }

    fn into_iced(self) -> iced::Task<T> {
        let Some(stream) = self.into_stream() else {
            return iced::Task::none();
        };
        iced::Task::stream(stream).then(|action| match action {
            Action::Output(output) => iced::Task::done(output),
            Action::Request(request) => crate::app::ui_request_into_iced(request),
        })
    }
}

/// 测试里一步步看这件活要做什么：先翻成 iced 的活再拆开，和 iced 外壳跑的一样。
#[cfg(test)]
pub(crate) fn into_iced_stream<T: Send + 'static>(
    task: Task<T>,
) -> Option<futures::stream::BoxStream<'static, iced_runtime::Action<T>>> {
    iced_runtime::task::into_stream(task.into_iced())
}

/// iced 交回的一步：消息照旧，别的操作换成不带消息类型的（iced 自己的这个转换不公开）。
enum IcedStep<T> {
    Output(T),
    Effect(iced_runtime::Action<Infallible>),
}

impl<T> From<iced_runtime::Action<T>> for IcedStep<T> {
    fn from(action: iced_runtime::Action<T>) -> Self {
        use iced_runtime::Action as Iced;
        Self::Effect(match action {
            Iced::Output(output) => return Self::Output(output),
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
}
