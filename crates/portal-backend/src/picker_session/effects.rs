//! 状态机对外请求的效果枚举：从 mod.rs 拆出以守住其 800 行上限。
//! 效果由 main 层翻译成 Task / IO，保证会话层逻辑
//! 可脱离窗口环境单测。

use std::path::PathBuf;

use tokio_util::sync::CancellationToken;

use crate::picker_session::confirm::UncheckedAnswer;
use crate::picker_session::PickerLocation;
use bennu_theme::address_bar::AddressSuggestionRequest;

/// 状态机对外请求的效果。
pub(crate) enum SessionEffect {
    None,
    /// 导航类扫描（进入/上级/面包屑/侧边栏回收站/初始 begin）：main 层除扫描外还
    /// 要把面包屑滚到当前段。与列表展开的 `ScanDirectory` 拆开，是
    /// 为了让「滚尾」只挂在导航上——展开行不该强滚面包屑。
    NavigateLocation(PickerLocation),
    /// 读展开的一行、多栏新开的一栏：结果按路径回填，不触发面包屑滚尾；收起了令牌就取消。
    ScanDirectory(PathBuf, CancellationToken),
    /// 重读这些位置（文件夹有变化、F5）：只扫描，不滚面包屑、不清列表。
    Rescan(Vec<PickerLocation>),
    /// 用户确认，携带选中路径。
    Confirmed(Vec<PathBuf>),
    /// 点了「保存」「选择」，交出去之前先在后台看看盘上是什么：回信 `AnswerChecked`。
    CheckAnswer(UncheckedAnswer),
    /// 地址栏交的是文件还是文件夹，在后台看：回信 `OpenedByPath`。
    LookAtTypedPath(PathBuf),
    /// 用户取消（Esc / 取消按钮）。
    Dismissed,
    /// 确认前先处理这些文件（转成调用方要的格式、去掉照片的拍摄地点）：main 层逐个处理，回信
    /// `ConversionProgressed` / `ConversionFinished`。
    PrepareFiles(Vec<crate::picker_session::conversion::PendingPreparation>),
    /// 转换中按了取消：停掉在跑的转换（窗口不关）。
    CancelConversion,
    /// 搜索框打字：等 120ms 没再打字（回信 `SearchInputStabilized`）再搜。
    StabilizeSearchInput {
        generation: u64,
    },
    /// Ctrl+F：聚焦搜索框并全选。
    FocusSearchInput,
    /// 右键菜单「复制路径」：放进剪贴板。
    CopyText(String),
    /// 改名小框打开了：聚焦名字框并选中主名。
    FocusRenameInput,
    /// 把这个条目改成这个名字：回信 `EntryRenamed`。
    RenameEntry {
        path: PathBuf,
        name: std::ffi::OsString,
    },
    /// 移到回收站：回信 `EntriesTrashed`。
    TrashEntries(Vec<PathBuf>),
    /// Ctrl+V：读剪贴板，回信 `ClipboardRead`。
    ReadClipboard,
    /// 把粘贴的图片存到 `path`（重名续编号）：回信 `PastedImageSaved`。
    SavePastedImage {
        path: PathBuf,
        bytes: std::sync::Arc<[u8]>,
    },
    /// 开「通过链接接收」的服务，进展回信 `PhoneReceive(Updated)`；`StopPhoneReceive` 停它。
    StartPhoneReceive,
    StopPhoneReceive,
    /// 新建文件夹的起名框打开了：聚焦名字框并全选。
    FocusNewFolderName,
    /// 在磁盘上建这个文件夹：回信 `NewFolderCreated`。
    CreateFolder(PathBuf),
    /// 窗口打开时读侧边栏数据（位置/收藏/设备/网络连接/标签……），与每窗重解析主题同模式；
    /// 各来源分开回信 `SidebarPartLoaded`。
    LoadSidebarData,
    /// 侧边栏设备挂载 / 解锁（先试钥匙串里存的密码）：回信 `SidebarDeviceActionFinished`。
    DeviceAction(
        bennu_sidebar::SidebarDeviceEntry,
        bennu_sidebar::SidebarDeviceAction,
    ),
    /// 解锁表单提交：回信 `UnlockFinished`。
    UnlockDevice(bennu_sidebar::UnlockAttempt),
    /// 侧边栏网络连接挂载（先查主程序已存凭证）：回信
    /// `SidebarConnectionMountFinished`。
    MountConnection(desktop_linux::NetworkConnectionId),
    /// 地址输入停笔 120ms 防抖：main 层 sleep 后回信
    /// `AddressSuggestionInputStabilized`，会话校验凭据再发起读取。
    StabilizeAddressInput {
        request: AddressSuggestionRequest,
    },
    /// 读取目录补全建议：main 层 `Task::perform(load_path_suggestions)` 后
    /// 回信 `AddressSuggestionsLoaded`。
    LoadPathSuggestions {
        request: AddressSuggestionRequest,
    },
}
