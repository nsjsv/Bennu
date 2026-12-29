//! 门户的状态机交回给外壳的活：Tondo 的 [`tondo_ui::Task`]，要窗口做的事是 [`PortalRequest`]，Tondo 外壳（`tondo_shell`）
//! 把它跑起来。见 `.trellis/tasks/12-19-tondo-portal/design.md` 第 1 步。

use bennu_tondo::launch_tokens::TokenReply;
use bennu_ui_types::window;
use futures::channel::oneshot;

pub(crate) type Task<T> = tondo_ui::Task<T, PortalRequest>;
pub(crate) type Action<T> = tondo_ui::task::Action<T, PortalRequest>;

pub(crate) enum PortalRequest {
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
    /// 字放进剪贴板。
    WriteClipboard(String),
    /// 读剪贴板里能粘贴进选择窗 `window` 的东西（文件、图片或文字），挑中的格式和原样的字节交给 `reply`。
    ReadClipboard {
        window: window::Id,
        reply: oneshot::Sender<ClipboardBytes>,
    },
    /// 对选择窗、预览窗做的事。
    Window {
        window: window::Id,
        action: WindowAction,
    },
    /// 要开别的程序了，向窗口管理器要一个激活令牌（见 [`bennu_tondo::launch_tokens::launching`]）。
    LaunchToken(TokenReply),
    /// 预览要窗口做的事。
    Preview(bennu_preview::task::PreviewRequest),
}

/// 剪贴板里挑中的那种格式和它的字节；什么都没有是 `Ok(None)`。
pub(crate) type ClipboardBytes = Result<Option<(String, Vec<u8>)>, String>;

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
    GainFocus,
    Close,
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

/// 问选择窗 `window` 的剪贴板；窗口没了、没人回话时什么都不交。
pub(crate) fn read_clipboard(window: window::Id) -> Task<ClipboardBytes> {
    let (reply, answer) = oneshot::channel();
    Task::request(PortalRequest::ReadClipboard { window, reply })
        .chain(Task::future(async move { answer.await.ok() }).and_then(Task::done))
}

pub(crate) fn window<T: Send + 'static>(window: window::Id, action: WindowAction) -> Task<T> {
    Task::request(PortalRequest::Window { window, action })
}

/// 门户说法的活。`Task::preview(..)` 这样调，要把它 `use` 进来。
pub(crate) trait PortalTask<T>: Sized {
    /// 预览交回的活：预览要窗口做的事换成门户的说法。
    fn preview(task: bennu_preview::task::Task<T>) -> Self;
}

impl<T: Send + 'static> PortalTask<T> for Task<T> {
    fn preview(task: bennu_preview::task::Task<T>) -> Self {
        task.map_request(PortalRequest::Preview)
    }
}
