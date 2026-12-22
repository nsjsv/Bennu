//! 状态机要窗口做的事（[`crate::task::Task`] 里的一步）：按「哪个输入框」说，不带界面库的控件
//! 编号，外壳各自去做。

use std::sync::Arc;

use futures::channel::oneshot;

use crate::file_drag_hit_test_bounds::MeasuredDragTargets;

pub(crate) enum UiRequest {
    /// 键盘给搜索框，里面的字全选上。
    FocusSearch,
    /// 改名框拿键盘焦点，名字照 `selection` 选上。
    FocusRename(TextSelection),
    WriteClipboard {
        target: ClipboardTarget,
        text: String,
    },
    /// 复制、剪切的文件放进剪贴板：几种格式各一份字节。
    CopyFiles(Vec<(String, Arc<[u8]>)>),
    /// 粘贴到文件夹里：剪贴板里的文件、图片或文字，挑中的格式和原样的字节交给 `reply`；什么都没有是
    /// `Ok(None)`。
    ReadDesktopClipboard(oneshot::Sender<Result<Option<(String, Vec<u8>)>, String>>),
    /// 读出来的字（没有字是 `None`）交给 `reply`。
    ReadClipboard {
        target: ClipboardTarget,
        reply: oneshot::Sender<Option<String>>,
    },
    /// 哪个文字控件拿着键盘焦点：文件区的键（删除、全选、撤销）先让给它。
    ReadTextFocus(oneshot::Sender<TextFocus>),
    /// 文本预览搜索条里的输入框有没有键盘焦点：在里面打的空格不是关预览。
    ReadPreviewFindFocus(oneshot::Sender<bool>),
    /// 量预览窗口所在的屏幕（预览按屏幕定窗口多大、原图解多大）：量不了就丢掉回话。
    MeasureDisplay(oneshot::Sender<Option<bennu_preview::preview::DisplayMetrics>>),
    /// 对着选中的项打开右键菜单（快捷键）。
    OpenContextMenu,
    /// 量拖放、框选要的落点在窗口里的位置。
    MeasureDragTargets(oneshot::Sender<MeasuredDragTargets>),
    /// 主窗口提到前面、拿焦点（再次启动、别的窗口里叫它）。`token` 是叫它的那一边给的激活令牌，窗口管理器
    /// 凭它放行。
    FocusMainWindow { token: Option<String> },
    /// 主窗口所在的屏幕；平台还没说过时是 `None`。
    ReadScreen(oneshot::Sender<Option<tondo::Screen>>),
    /// 开着的预览窗口拿焦点。
    FocusPreviewWindow,
    /// 键盘交给预览内容（内容刚出现、盖着它的搜索条刚关掉）。
    FocusPreviewContent,
}

pub(crate) enum TextFocus {
    /// 没有文字控件拿着焦点，键归文件区。
    NoText,
}

/// 改名框拿焦点时名字怎么选。
pub(crate) enum TextSelection {
    All,
    /// 第 `start` 到第 `end` 个字（按字素数，不是字节）：改名时只选不带扩展名的那段。
    Range {
        start: usize,
        end: usize,
    },
}

/// 剪贴板，或者选中即复制、中键粘贴的那个主选区。
#[derive(Clone, Copy)]
pub(crate) enum ClipboardTarget {
    Standard,
    Primary,
}

impl From<bennu_preview::task::PreviewRequest> for UiRequest {
    fn from(request: bennu_preview::task::PreviewRequest) -> Self {
        use bennu_preview::task::PreviewRequest;
        use bennu_preview::text_document::ClipboardTarget as PreviewClipboard;
        match request {
            PreviewRequest::WriteClipboard { target, text } => Self::WriteClipboard {
                target: match target {
                    PreviewClipboard::Standard => ClipboardTarget::Standard,
                    PreviewClipboard::Primary => ClipboardTarget::Primary,
                },
                text,
            },
            PreviewRequest::MeasureDisplay(reply) => Self::MeasureDisplay(reply),
            PreviewRequest::ReadFindInputFocus(reply) => Self::ReadPreviewFindFocus(reply),
            // 主窗口这边只开一个预览窗口，不用按编号认。
            PreviewRequest::FocusWindow(_) => Self::FocusPreviewWindow,
            PreviewRequest::FocusContentKeyboard => Self::FocusPreviewContent,
        }
    }
}
