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
    /// 开预览窗口：`window` 是它以后的编号，有 `owner` 时挂在它下面（合成器当对话框，摆在主人旁边、保持在它上面）。
    OpenWindow {
        window: bennu_ui_types::window::Id,
        owner: Option<bennu_ui_types::window::Id>,
        settings: PreviewWindowSettings,
    },
    /// 要开着的预览窗口做的事。窗口还按 iced 的编号认：宿主的消息里也是它。
    Window {
        window: bennu_ui_types::window::Id,
        request: PreviewWindowRequest,
    },
    /// 这块滚动区滚到这里（逻辑像素）。滚动区按宿主交进来的 iced 控件编号认：主窗口、文件选择门户各自给，
    /// 换成按区域说要两个宿主一起换。
    ScrollTo {
        region: bennu_ui_types::widget::Id,
        x: f32,
        y: f32,
    },
    /// 键盘给文本预览搜索条的输入框，里面的字全选（直接打字就替换）。
    FocusFindInput,
    /// 把 Markdown 的第几块滚进视口：已经看得见就不动，否则放到视口约三分之一高处。
    RevealMarkdownBlock(usize),
    /// 键盘交给预览内容（文本查看器、Markdown 和音视频的按键壳），别的输入框都失焦。
    FocusContentKeyboard,
}

/// 开预览窗口用的：内容区多大、按哪一档定最小尺寸、一开就全屏不全屏，宿主的程序身份。
pub struct PreviewWindowSettings {
    pub profile: crate::preview::PreviewWindowProfile,
    pub size: crate::preview::PreviewSize,
    pub fullscreen: bool,
    pub identity: crate::engine::PreviewWindowIdentity,
}

pub enum PreviewWindowRequest {
    /// 内容区最小能缩到这么大。
    SetMinContentSize(crate::preview::PreviewSize),
    /// 内容区改成这么大。
    ResizeContent(crate::preview::PreviewSize),
    /// 全屏，或者回到普通窗口。
    SetFullscreen(bool),
    GainFocus,
    Close,
}

/// 放进剪贴板。
pub(crate) fn write_clipboard<T: Send + 'static>(
    target: crate::text_document::ClipboardTarget,
    text: String,
) -> Task<T> {
    Task::request(PreviewRequest::WriteClipboard { target, text })
}

/// 要预览窗口做一件事。
pub(crate) fn preview_window<T: Send + 'static>(
    window: bennu_ui_types::window::Id,
    request: PreviewWindowRequest,
) -> Task<T> {
    Task::request(PreviewRequest::Window { window, request })
}

/// 宿主给的这块滚动区滚到这里。
pub(crate) fn scroll_to<T: Send + 'static>(
    region: bennu_ui_types::widget::Id,
    x: f32,
    y: f32,
) -> Task<T> {
    Task::request(PreviewRequest::ScrollTo { region, x, y })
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
