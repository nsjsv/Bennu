//! 预览交回给宿主的活：Tondo 的 [`tondo_ui::Task`]，要窗口做的事是 [`PreviewRequest`]。宿主（主窗口、文件选择门户）
//! 用 `map_request` 换成自己的说法。见 `.trellis/tasks/12-14-tondo-preview-window/design.md` 第 1 步。

pub type Task<T> = tondo_ui::Task<T, PreviewRequest>;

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
    /// 开着的预览窗口拿焦点。窗口还按引擎给的编号认：宿主的消息里也是它。
    FocusWindow(bennu_ui_types::window::Id),
    /// 键盘交给预览内容（文本查看器、Markdown 和音视频的按键壳），别的输入框都失焦。
    FocusContentKeyboard,
}

/// 放进剪贴板。
pub(crate) fn write_clipboard<T: Send + 'static>(
    target: crate::text_document::ClipboardTarget,
    text: String,
) -> Task<T> {
    Task::request(PreviewRequest::WriteClipboard { target, text })
}

/// 开着的预览窗口拿焦点。
pub(crate) fn focus_window<T: Send + 'static>(window: bennu_ui_types::window::Id) -> Task<T> {
    Task::request(PreviewRequest::FocusWindow(window))
}

/// 量屏幕：问宿主（[`PreviewRequest::MeasureDisplay`]）。宿主量不了（丢了回话）时是没量到，和 iced 那边找不到
/// 窗口、量不到屏幕一样。
pub(crate) fn measure_display() -> Task<Option<crate::preview::DisplayMetrics>> {
    let (reply, answer) = futures::channel::oneshot::channel();
    Task::request(PreviewRequest::MeasureDisplay(reply)).chain(Task::future(async move {
        // 宿主量不了时丢了回话：当没量到。
        answer.await.unwrap_or(None)
    }))
}

#[cfg(test)]
mod tests {


}
