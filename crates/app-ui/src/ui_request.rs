//! 状态机要窗口做的事（[`crate::task::Task`] 里的一步）：按「哪个输入框」说，不带界面库的控件
//! 编号，外壳各自去做。

use std::path::PathBuf;

use bennu_tondo::launch_tokens::TokenReply;
use futures::channel::oneshot;

use crate::model::ClipboardBatch;
use crate::shortcuts::SelectionMove;

pub(crate) enum UiRequest {
    /// 键盘给搜索框，里面的字全选上。
    FocusSearch,
    /// 改名框拿键盘焦点，名字照 `selection` 选上。
    FocusRename(TextSelection),
    WriteClipboard {
        target: ClipboardTarget,
        text: String,
    },
    /// 复制、剪切的这批文件放进剪贴板。
    CopyFiles(ClipboardBatch),
    /// 粘贴到文件夹里：`wanted` 里排在最前面、剪贴板里也有的那种格式，和原样的字节交给 `reply`；一种都没有
    /// 是 `Ok(None)`。
    ReadClipboardFormat {
        wanted: &'static [&'static str],
        reply: oneshot::Sender<ClipboardFormatRead>,
    },
    /// 读出来的字（没有字是 `None`）交给 `reply`。
    ReadClipboard {
        target: ClipboardTarget,
        reply: oneshot::Sender<Option<String>>,
    },
    /// 量预览窗口所在的屏幕（预览按屏幕定窗口多大、原图解多大）：量不了就丢掉回话。
    MeasureDisplay(oneshot::Sender<Option<bennu_preview::preview::DisplayMetrics>>),
    /// 对着选中的项打开右键菜单（快捷键）。
    OpenContextMenu,
    /// 文件列表的光标走一步（字母当方向键用时）。
    MoveInFiles(SelectionMove),
    /// 主窗口提到前面、拿焦点（再次启动、别的窗口里叫它）。`token` 是叫它的那一边给的激活令牌，窗口管理器
    /// 凭它放行。
    FocusMainWindow { token: Option<String> },
    /// 主窗口所在的屏幕；平台还没说过时是 `None`。
    ReadScreen(oneshot::Sender<Option<tondo::Screen>>),
    /// 要开别的程序了，向窗口管理器要一个激活令牌（见 [`crate::task::launching`]）。
    LaunchToken(TokenReply),
    /// 各开一个编辑窗口；已经在改的把它的窗口提到前面。`token` 同上，给头一个。
    EditArticles {
        paths: Vec<PathBuf>,
        token: Option<String>,
    },
    /// 开着的预览窗口拿焦点。
    FocusPreviewWindow,
    /// 键盘交给预览内容（内容刚出现、盖着它的搜索条刚关掉）。
    FocusPreviewContent,
}

pub(crate) type ClipboardFormatRead = Result<Option<(String, Vec<u8>)>, String>;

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
            // 主窗口这边只开一个预览窗口，不用按编号认。
            PreviewRequest::FocusWindow(_) => Self::FocusPreviewWindow,
            PreviewRequest::FocusContentKeyboard => Self::FocusPreviewContent,
        }
    }
}
