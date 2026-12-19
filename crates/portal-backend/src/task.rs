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
    /// 把键盘焦点给会话里这个输入框，里面的字照 `selection` 选上。
    Focus {
        request_path: String,
        field: PortalField,
        selection: TextSelection,
    },
    /// 光标挪到这个输入框里字的末尾，焦点不动。
    MoveCursorToEnd {
        request_path: String,
        field: PortalField,
    },
    /// 会话里的地址输入框还拿着键盘焦点没有，答给 `reply`；答不上来就丢掉回话。
    ReadAddressFocus {
        request_path: String,
        reply: oneshot::Sender<bool>,
    },
    /// 字放进剪贴板。
    WriteClipboard(String),
    /// 对选择窗、预览窗做的事。
    Window {
        window: window::Id,
        action: WindowAction,
    },
    /// 窗口 `window` 现在最大化着没有，答给 `reply`。
    ReadMaximized {
        window: window::Id,
        reply: oneshot::Sender<bool>,
    },
    /// 预览要窗口做的事。
    Preview(bennu_preview::task::PreviewRequest),
    /// 还是 iced 说法的事（开窗口、拿原生窗口）：只有 iced 外壳做得了，Tondo 外壳按自己的状态开窗口；iced 删掉时
    /// 跟着删。
    Iced(iced_runtime::Action<Infallible>),
}

/// 选择窗里能拿键盘焦点的输入框。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PortalField {
    Address,
    Search,
    Rename,
    NewFolderName,
    /// 保存窗的文件名。
    SaveName,
}

/// 给焦点时里面的字怎么选。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextSelection {
    /// 不动（光标在哪就在哪）。
    Keep,
    All,
    /// 第 `start` 到第 `end` 个字（按字素数，不是字节）：改名、保存时只选不带扩展名的那段。
    Range {
        start: usize,
        end: usize,
    },
}

/// 对一个窗口做的事。
#[derive(Clone, Copy, Debug)]
pub(crate) enum WindowAction {
    /// 按着鼠标拖窗口（自己画的顶栏）。
    Drag,
    /// 按着鼠标从这条边拖大小。
    DragResize(window::Direction),
    Minimize,
    ToggleMaximize,
    GainFocus,
    Close,
    /// 改成这么大（逻辑像素）。
    Resize(iced::Size),
}

/// 把键盘焦点给会话 `request_path` 的输入框 `field`。
pub(crate) fn focus<T: Send + 'static>(
    request_path: &str,
    field: PortalField,
    selection: TextSelection,
) -> Task<T> {
    Task::request(PortalRequest::Focus {
        request_path: request_path.to_owned(),
        field,
        selection,
    })
}

pub(crate) fn move_cursor_to_end<T: Send + 'static>(
    request_path: &str,
    field: PortalField,
) -> Task<T> {
    Task::request(PortalRequest::MoveCursorToEnd {
        request_path: request_path.to_owned(),
        field,
    })
}

pub(crate) fn window<T: Send + 'static>(window: window::Id, action: WindowAction) -> Task<T> {
    Task::request(PortalRequest::Window { window, action })
}

/// 问窗口 `window`（会话 `request_path`）的地址输入框还有没有焦点，回信 `AddressInputFocusChecked`。
pub(crate) fn read_address_focus(window: window::Id, request_path: &str) -> Task<Message> {
    let (reply, answer) = oneshot::channel();
    Task::request(PortalRequest::ReadAddressFocus {
        request_path: request_path.to_owned(),
        reply,
    })
    .chain(
        Task::future(async move {
            // 答不上来（丢了回话）就不回信，编辑照旧。
            answer
                .await
                .ok()
                .map(|is_focused| Message::AddressInputFocusChecked { window, is_focused })
        })
        .and_then(Task::done),
    )
}

/// 切换窗口 `window` 的最大化，然后看它是不是最大化了，回信 `WindowMaximizeObserved`。
pub(crate) fn toggle_maximized(window: window::Id) -> Task<Message> {
    let (reply, answer) = oneshot::channel();
    self::window(window, WindowAction::ToggleMaximize)
        .chain(Task::request(PortalRequest::ReadMaximized {
            window,
            reply,
        }))
        .chain(
            Task::future(async move {
                // 窗口已经没了（丢了回话）就不回信。
                answer
                    .await
                    .ok()
                    .map(|maximized| Message::WindowMaximizeObserved { window, maximized })
            })
            .and_then(Task::done),
        )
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
        PortalRequest::Focus {
            request_path,
            field,
            selection,
        } => crate::iced_requests::focus(&request_path, field, selection),
        PortalRequest::MoveCursorToEnd {
            request_path,
            field,
        } => iced::widget::operation::move_cursor_to_end(crate::iced_requests::input_id(
            &request_path,
            field,
        )),
        PortalRequest::ReadAddressFocus {
            request_path,
            reply,
        } => crate::iced_requests::read_address_focus(&request_path, reply),
        PortalRequest::WriteClipboard(text) => iced::clipboard::write(text),
        PortalRequest::Window { window, action } => crate::iced_requests::window(window, action),
        PortalRequest::ReadMaximized { window, reply } => {
            let mut reply = Some(reply);
            iced::window::is_maximized(window).then(move |maximized| {
                // iced 只回一次；等的那件活已经被丢掉时没人收。
                if let Some(reply) = reply.take() {
                    let _ = reply.send(maximized);
                }
                iced::Task::none()
            })
        }
        PortalRequest::Preview(request) => bennu_preview::task::request_into_iced(request),
        PortalRequest::Iced(action) => iced_runtime::task::effect(action),
    }
}
