//! 预览交回给宿主的活：Tondo 的 [`tondo_ui::Task`]，要窗口做的事是 [`PreviewRequest`]。宿主（主窗口、文件选择门户）
//! 用 `map_request` 换成自己的说法。见 `.trellis/tasks/12-14-tondo-preview-window/design.md` 第 1 步。

use std::convert::Infallible;

use futures::stream::StreamExt;

pub type Task<T> = tondo_ui::Task<T, PreviewRequest>;
pub type Action<T> = tondo_ui::task::Action<T, PreviewRequest>;

pub enum PreviewRequest {
    /// 复制选中的字、安装命令：放进剪贴板（或选中即复制的主选区）。
    WriteClipboard {
        target: crate::text_document::ClipboardTarget,
        text: String,
    },
    /// 量预览窗口所在的屏幕：多少物理像素、缩放多少倍。宿主知道就回，量不了就把 `reply` 丢掉（等的那边当没量到）。
    MeasureDisplay(futures::channel::oneshot::Sender<Option<crate::preview::DisplayMetrics>>),
    /// 文本预览搜索条里的输入框有没有键盘焦点（在里面打空格不是关预览）。宿主答不上来就把 `reply` 丢掉。
    ReadFindInputFocus(futures::channel::oneshot::Sender<bool>),
    /// 还是 iced 说法的事（开关预览窗口、控件操作）：只有 iced 宿主做得了；1b 以后换成自己的说法，iced 删掉时跟着删。
    Iced(iced_runtime::Action<Infallible>),
}

/// iced 说法的活原样带上：iced 交回的消息照旧，别的每一步交给 `effect` 装成宿主的请求。不先让一次（
/// [`tondo_ui::Task::from_actions`]），和别的活一起 `batch` 时先后和 iced 一样。
pub fn from_iced<T: Send + 'static, R: Send + 'static>(
    task: iced::Task<T>,
    effect: fn(iced_runtime::Action<Infallible>) -> R,
) -> tondo_ui::Task<T, R> {
    use iced_runtime::Action as Iced;
    let Some(stream) = iced_runtime::task::into_stream(task) else {
        return tondo_ui::Task::none();
    };
    // iced 自己的「换掉消息类型」不公开，只好一项项抄。
    tondo_ui::Task::from_actions(stream.map(move |action| {
        tondo_ui::task::Action::Request(effect(match action {
            Iced::Output(output) => return tondo_ui::task::Action::Output(output),
            Iced::LoadFont { bytes, channel } => Iced::LoadFont { bytes, channel },
            Iced::Widget(operation) => Iced::Widget(operation),
            Iced::Clipboard(action) => Iced::Clipboard(action),
            Iced::Window(action) => Iced::Window(action),
            Iced::System(action) => Iced::System(action),
            Iced::Image(action) => Iced::Image(action),
            Iced::Reload => Iced::Reload,
            Iced::Exit => Iced::Exit,
        }))
    }))
}

/// 放进剪贴板。
pub fn write_clipboard<T: Send + 'static>(
    target: crate::text_document::ClipboardTarget,
    text: String,
) -> Task<T> {
    Task::request(PreviewRequest::WriteClipboard { target, text })
}

/// 预览自己的 iced 说法的活。
pub fn iced<T: Send + 'static>(task: iced::Task<T>) -> Task<T> {
    from_iced(task, PreviewRequest::Iced)
}

/// iced 宿主（文件选择门户）跑它：一步步翻回 iced 的活。
pub fn into_iced<T: Send + 'static>(task: Task<T>) -> iced::Task<T> {
    let Some(stream) = task.into_stream() else {
        return iced::Task::none();
    };
    iced::Task::stream(stream).then(|action| match action {
        Action::Output(output) => iced::Task::done(output),
        Action::Request(request) => request_into_iced(request),
    })
}

/// iced 宿主怎么做预览要窗口做的一件事。
pub fn request_into_iced<T: Send + 'static>(request: PreviewRequest) -> iced::Task<T> {
    match request {
        PreviewRequest::Iced(effect) => iced_runtime::task::effect(effect),
        PreviewRequest::WriteClipboard { target, text } => match target {
            crate::text_document::ClipboardTarget::Standard => iced::clipboard::write(text),
            crate::text_document::ClipboardTarget::Primary => iced::clipboard::write_primary(text),
        },
        PreviewRequest::MeasureDisplay(reply) => iced_measure_display(reply),
        PreviewRequest::ReadFindInputFocus(reply) => {
            crate::text_find_bar::iced_find_input_focused(reply)
        }
    }
}

/// 量屏幕：问宿主（[`PreviewRequest::MeasureDisplay`]）。宿主量不了（丢了回话）时是没量到，和 iced 那边找不到
/// 窗口、量不到屏幕一样。
pub fn measure_display() -> Task<Option<crate::preview::DisplayMetrics>> {
    let (reply, answer) = futures::channel::oneshot::channel();
    Task::request(PreviewRequest::MeasureDisplay(reply)).chain(Task::future(async move {
        // 宿主量不了时丢了回话：当没量到。
        answer.await.unwrap_or(None)
    }))
}

/// iced 宿主量屏幕：最近的那个窗口所在的显示器，按 iced 的逻辑大小乘缩放。量完回话；等的那件活已经被丢掉时
/// 没人收，不用管。
pub fn iced_measure_display<T: Send + 'static>(
    reply: futures::channel::oneshot::Sender<Option<crate::preview::DisplayMetrics>>,
) -> iced::Task<T> {
    let mut reply = Some(reply);
    iced::window::latest()
        .then(|window| match window {
            Some(window) => iced::window::monitor_size(window).then(move |logical| {
                iced::window::scale_factor(window).map(move |scale_factor| {
                    logical.map(|size| crate::preview::DisplayMetrics {
                        pixels: iced::Size::new(
                            (size.width * scale_factor).round() as u32,
                            (size.height * scale_factor).round() as u32,
                        ),
                        scale_factor,
                    })
                })
            }),
            None => iced::Task::done(None),
        })
        .then(move |display| {
            if let Some(reply) = reply.take() {
                // 等的那件活已经被丢掉时没人收。
                let _ = reply.send(display);
            }
            iced::Task::none()
        })
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;

    use super::{measure_display, Action, PreviewRequest};
    use crate::preview::DisplayMetrics;

    /// 宿主怎么回，量屏幕就得到什么；宿主丢了回话是没量到。
    fn measured(answer: Option<DisplayMetrics>, drop_reply: bool) -> Vec<Option<DisplayMetrics>> {
        let stream = measure_display().into_stream().expect("有活");
        futures::executor::block_on(async move {
            let mut stream = stream;
            let mut outputs = Vec::new();
            while let Some(action) = stream.next().await {
                match action {
                    Action::Request(PreviewRequest::MeasureDisplay(reply)) => match drop_reply {
                        true => drop(reply),
                        false => reply.send(answer).expect("还在等"),
                    },
                    Action::Request(_) => panic!("只量屏幕"),
                    Action::Output(display) => outputs.push(display),
                }
            }
            outputs
        })
    }

    #[test]
    fn the_display_is_what_the_host_measured() {
        let screen = DisplayMetrics {
            pixels: iced::Size::new(2560, 1440),
            scale_factor: 1.5,
        };
        assert_eq!(measured(Some(screen), false), [Some(screen)]);
        assert_eq!(measured(None, true), [None], "宿主量不了");
    }
}
