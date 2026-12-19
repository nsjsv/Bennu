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
        Action::Request(PreviewRequest::Iced(effect)) => iced_runtime::task::effect(effect),
        Action::Request(PreviewRequest::WriteClipboard { target, text }) => match target {
            crate::text_document::ClipboardTarget::Standard => iced::clipboard::write(text),
            crate::text_document::ClipboardTarget::Primary => iced::clipboard::write_primary(text),
        },
    })
}
