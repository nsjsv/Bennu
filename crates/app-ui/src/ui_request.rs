//! 状态机要窗口做的事（[`crate::task::Task`] 里的一步）：按「哪个输入框、哪块滚动区」说，不带界面库的控件
//! 编号，外壳各自去做。

use std::path::PathBuf;

use bennu_theme::AppearanceMode;
use desktop_linux::{WaylandWindowHandle, X11DndWindowHandle};
use futures::channel::oneshot;

use crate::file_drag_hit_test_bounds::MeasuredDragTargets;
use crate::model::{BrowserPaneId, ScrollbarRegion};

// Tondo 外壳还没接上的请求（滚动、窗口、量位置、预览……）里的内容现在没人读，见 `tondo_main.rs`
// 的 `perform`。状态机已经按这些请求在说话，接上一个才去掉一个，不要为了警告删字段。
#[allow(dead_code)]
pub(crate) enum UiRequest {
    /// 把键盘焦点给这个输入框，里面的字照 `selection` 选上。
    Focus {
        field: TextField,
        selection: TextSelection,
    },
    /// 光标挪到末尾，焦点不动（补全、打字跳进地址栏以后接着打）。
    MoveCursorToEnd(TextField),
    /// 滚到这里（逻辑像素）；`None` 的那个方向不动。
    ScrollTo {
        area: ScrollArea,
        x: Option<f32>,
        y: Option<f32>,
    },
    /// 从现在的位置再滚这么多（逻辑像素）。
    ScrollBy { area: ScrollArea, x: f32, y: f32 },
    WriteClipboard {
        target: ClipboardTarget,
        text: String,
    },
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
    /// 这个输入框有没有键盘焦点。
    ReadFieldFocus {
        field: TextField,
        reply: oneshot::Sender<bool>,
    },
    /// 分栏横着滚得最少，让 `left` 到 `right`（内容里的横坐标，逻辑像素）整段露出来：已经看得见就不动。
    RevealColumns {
        pane: BrowserPaneId,
        left: f32,
        right: f32,
    },
    /// 量拖放、框选、键盘右键菜单要的落点在窗口里的位置。
    MeasureDragTargets(oneshot::Sender<MeasuredDragTargets>),
    /// 渲染器自己报的后端和显卡（诊断信息用）。
    ReadRendererInfo(oneshot::Sender<RendererInfo>),
    /// 开主窗口（启动时、关了以后又叫出来），图标按这个深浅；开好了回话。
    OpenMainWindow {
        window: bennu_ui_types::window::Id,
        look: AppearanceMode,
        opened: oneshot::Sender<()>,
    },
    /// 要一个窗口（主窗口、预览窗口）做的事。窗口还按 iced 的编号认：消息里的窗口也是它，阶段 4 一起换。
    Window {
        window: bennu_ui_types::window::Id,
        request: WindowRequest,
    },
    /// 收尾都做完了，程序退出。
    Exit,
    /// 预览要宿主做、主窗口没有自己说法的事（预览窗口、预览里的滚动和焦点）。
    Preview(bennu_preview::task::PreviewRequest),
}

// Tondo 外壳还没接上的请求（滚动、窗口、量位置、预览……）里的内容现在没人读，见 `tondo_main.rs`
// 的 `perform`。状态机已经按这些请求在说话，接上一个才去掉一个，不要为了警告删字段。
#[allow(dead_code)]
pub(crate) enum WindowRequest {
    ReadMaximized(oneshot::Sender<bool>),
    /// 全屏，或者回到普通窗口。
    SetFullscreen(bool),
    GainFocus,
    Close,
    /// 改成这么大（逻辑像素）。
    Resize {
        width: f32,
        height: f32,
    },
    /// 现在多大（逻辑像素）。
    ReadSize(oneshot::Sender<(f32, f32)>),
    ReadScaleFactor(oneshot::Sender<f32>),
    /// 窗口所在的屏幕多大（逻辑像素）；量不到是 `None`。
    ReadMonitorSize(oneshot::Sender<Option<(f32, f32)>>),
    /// 换成这种深浅的程序图标。
    SetIcon(AppearanceMode),
    /// 拖放线程借的 Wayland 窗口；不在 Wayland 上是 `None`。
    ReadWaylandDndHandle(oneshot::Sender<Result<Option<WaylandWindowHandle>, String>>),
    /// 拖放线程借的 X11 窗口；不在 X11 上是 `None`。
    ReadX11DndHandle(oneshot::Sender<Result<Option<X11DndWindowHandle>, String>>),
}

/// 画面是谁画的：渲染器报的原话，没报的是空字符串。
pub(crate) struct RendererInfo {
    pub(crate) backend: String,
    pub(crate) adapter: String,
}

pub(crate) enum TextFocus {
    /// 没有文字控件拿着焦点，键归文件区。
    NoText,
}

// Tondo 外壳还没接上的请求（滚动、窗口、量位置、预览……）里的内容现在没人读，见 `tondo_main.rs`
// 的 `perform`。状态机已经按这些请求在说话，接上一个才去掉一个，不要为了警告删字段。
#[allow(dead_code)]
/// 主窗口里会滚的一块。
pub(crate) enum ScrollArea {
    /// 带平滑滚动条的那些（列表、网格、各栏、标签条、地址栏……）。
    Smooth(ScrollbarRegion),
    /// 分栏视图横着滚的那一条。
    Columns(BrowserPaneId),
    FolderTree,
}

// Tondo 外壳还没接上的请求（滚动、窗口、量位置、预览……）里的内容现在没人读，见 `tondo_main.rs`
// 的 `perform`。状态机已经按这些请求在说话，接上一个才去掉一个，不要为了警告删字段。
#[allow(dead_code)]
/// 主窗口里能拿键盘焦点的输入框。
pub(crate) enum TextField {
    Search,
    SuperBox,
    Rename,
    Address(BrowserPaneId),
    TagEditor,
    /// 批量改名的预览里，改这一项新名字的那个框。
    BatchRenameName(PathBuf),
    OpenWithQuery,
    TerminalSearch,
}

/// 给焦点时里面的字怎么选。
pub(crate) enum TextSelection {
    /// 不动（光标在哪就在哪）。
    Keep,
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
            request @ (PreviewRequest::OpenWindow { .. }
            | PreviewRequest::Window { .. }
            | PreviewRequest::ScrollTo { .. }
            | PreviewRequest::FocusFindInput
            | PreviewRequest::RevealMarkdownBlock(_)
            | PreviewRequest::FocusContentKeyboard) => Self::Preview(request),
        }
    }
}
