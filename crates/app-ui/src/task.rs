//! 主窗口的状态机交回给外壳的活：Tondo 的 [`tondo_ui::Task`]，要窗口做的事是 [`UiRequest`]。外壳（现在是 iced，主窗口
//! 搬到 Tondo 以后是 Tondo）各自把它跑起来。见 `.trellis/tasks/12-17-tondo-main-window/design.md` 阶段 1。

use futures::channel::oneshot;

use crate::ui_request::{ClipboardTarget, UiRequest};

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
    /// 预览交回的活：预览要窗口做的事换成主窗口的说法。
    fn preview(task: bennu_preview::task::Task<T>) -> Self;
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

    fn preview(task: bennu_preview::task::Task<T>) -> Self {
        task.map_request(UiRequest::from)
    }
}

/// 问外壳一件事，交回它的回话。外壳答不上来（丢了回话：Tondo 外壳还没有的事、外壳在退出）就什么都不交，
/// 等着回话往下做的也不做。
pub(crate) fn ask<A: Send + 'static>(
    request: impl FnOnce(oneshot::Sender<A>) -> UiRequest,
) -> Task<A> {
    let (reply, answer) = oneshot::channel();
    Task::request(request(reply))
        .chain(Task::future(async move { answer.await.ok() }).and_then(Task::done))
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;

    use super::{ask, Action};
    use crate::ui_request::UiRequest;

    /// 外壳怎么回，问的就交回什么；外壳丢了回话（答不上来）就什么都不交。
    fn answered(answer: Option<Option<tondo::Screen>>) -> usize {
        let stream = ask(UiRequest::ReadScreen).into_stream().expect("有活");
        let answers: Vec<Option<tondo::Screen>> = futures::executor::block_on(
            stream
                .filter_map(|action| async move {
                    match action {
                        Action::Request(UiRequest::ReadScreen(reply)) => {
                            match answer {
                                Some(screen) => reply.send(screen).expect("还在等"),
                                None => drop(reply),
                            }
                            None
                        }
                        Action::Request(_) => panic!("只问屏幕"),
                        Action::Output(screen) => Some(screen),
                    }
                })
                .collect(),
        );
        answers.len()
    }

    #[test]
    fn a_question_hands_back_what_the_shell_answered_and_nothing_when_it_cannot() {
        assert_eq!(answered(Some(None)), 1);
        assert_eq!(answered(None), 0, "外壳答不上来");
    }
}
