//! 门户的状态机交回给外壳的活：Tondo 的 [`tondo_ui::Task`]，要窗口做的事是 [`PortalRequest`]。外壳（现在是 iced，
//! 搬到 Tondo 以后是 Tondo）各自把它跑起来。见 `.trellis/tasks/12-19-tondo-portal/design.md` 第 1 步。

use std::convert::Infallible;

use bennu_theme::scrollbar::ScrollbarViewport;
use futures::channel::oneshot;
use iced::window;

use crate::picker_session::scrollbar::ScrollRequest;
use crate::picker_session::{SessionMessage, SessionScrollRegion};
use crate::Message;

pub(crate) type Task<T> = tondo_ui::Task<T, PortalRequest>;
pub(crate) type Action<T> = tondo_ui::task::Action<T, PortalRequest>;

pub(crate) enum PortalRequest {
    /// 量会话（请求路径 `request_path`）里这一块的布局，量到的交给 `reply`；量不到（这一块还没画出来）就丢掉回话。
    MeasureScroll {
        request_path: String,
        region: SessionScrollRegion,
        reply: oneshot::Sender<ScrollbarViewport>,
    },
    /// 会话里这一块滚到这里（逻辑像素）。
    ScrollTo {
        request_path: String,
        region: SessionScrollRegion,
        x: f32,
        y: f32,
    },
    /// 预览要窗口做的事。
    Preview(bennu_preview::task::PreviewRequest),
    /// 还是 iced 说法的事（开关、挪窗口，输入框的焦点和选区）：只有 iced 外壳做得了；换成自己的说法以后删。
    Iced(iced_runtime::Action<Infallible>),
}

/// 门户说法的活。`Task::iced(..)` 这样调，要把它 `use` 进来。
pub(crate) trait PortalTask<T>: Sized {
    /// iced 说法的活原样带上。
    fn iced(task: iced::Task<T>) -> Self;
    /// 预览交回的活：预览要窗口做的事换成门户的说法。
    fn preview(task: bennu_preview::task::Task<T>) -> Self;
    /// iced 外壳跑它：按顺序一步步翻成 iced 的活。
    fn into_iced(self) -> iced::Task<T>;
}

impl<T: Send + 'static> PortalTask<T> for Task<T> {
    fn iced(task: iced::Task<T>) -> Self {
        bennu_preview::task::from_iced(task, PortalRequest::Iced)
    }

    fn preview(task: bennu_preview::task::Task<T>) -> Self {
        task.map_request(PortalRequest::Preview)
    }

    fn into_iced(self) -> iced::Task<T> {
        let Some(stream) = self.into_stream() else {
            return iced::Task::none();
        };
        iced::Task::stream(stream).then(|action| match action {
            Action::Output(output) => iced::Task::done(output),
            Action::Request(request) => request_into_iced(request),
        })
    }
}

/// 选择窗口 `window`（会话请求路径 `request_path`）要的滚动的事；量到的布局回信 `ScrollbarLayoutVerified`。
pub(crate) fn scroll(
    window: window::Id,
    request_path: &str,
    requests: impl IntoIterator<Item = ScrollRequest>,
) -> Task<Message> {
    let request_path = request_path.to_owned();
    Task::batch(requests.into_iter().map(|request| match request {
        ScrollRequest::MeasureLayout(region) => {
            let (reply, answer) = oneshot::channel();
            Task::request(PortalRequest::MeasureScroll {
                request_path: request_path.clone(),
                region,
                reply,
            })
            .chain(
                Task::future(async move {
                    // 量不到（丢了回话）就不回信。
                    answer.await.ok().map(|viewport| {
                        Message::Session(
                            window,
                            SessionMessage::ScrollbarLayoutVerified { region, viewport },
                        )
                    })
                })
                .and_then(Task::done),
            )
        }
        ScrollRequest::ScrollTo { region, x, y } => Task::request(PortalRequest::ScrollTo {
            request_path: request_path.clone(),
            region,
            x,
            y,
        }),
    }))
}

/// iced 外壳怎么做一件要窗口做的事。
fn request_into_iced<T: Send + 'static>(request: PortalRequest) -> iced::Task<T> {
    match request {
        PortalRequest::MeasureScroll {
            request_path,
            region,
            reply,
        } => crate::iced_scroll::measure_scroll(&request_path, region, reply),
        PortalRequest::ScrollTo {
            request_path,
            region,
            x,
            y,
        } => crate::iced_scroll::scroll_to(&request_path, region, x, y),
        PortalRequest::Preview(request) => bennu_preview::task::request_into_iced(request),
        PortalRequest::Iced(action) => iced_runtime::task::effect(action),
    }
}
