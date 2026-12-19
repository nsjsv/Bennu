//! 视图事件（会话消息）集合。独立成文件控制 mod.rs 的行数；语义实现
//! 分布在各子模块，本文件只定义消息形状。

use bennu_theme::address_bar::AddressSuggestionRequest;
use bennu_theme::scroll_report::ScrollMotion;

use super::scrollbar::ScrollbarViewport;
use super::sidebar::SidebarEntryId;
use super::thumbnails::{CachedThumbnail, ThumbnailLoadFailed, ThumbnailRequest};
use super::{
    DirectoryScanResult, ListColumn, PathSuggestionDirection, PickerViewMode, SelectionGesture,
    SessionScrollRegion,
};
use std::path::PathBuf;

/// 视图事件。
#[derive(Debug, Clone)]
pub(crate) enum SessionMessage {
    ScanReady(Box<DirectoryScanResult>),
    /// 列表、大图里点了一个条目（视图报裸点击，手势由 main 按修饰键合成）。
    EntryClicked {
        path: PathBuf,
        gesture: SelectionGesture,
    },
    EntryDoubleClicked {
        path: PathBuf,
    },
    /// 列表自己认完的选中（点、Ctrl 点、Shift 点、框选都在控件里算好了）：选中这些，`cursor` 是刚点的那一项。
    EntriesChosen {
        paths: Vec<PathBuf>,
        cursor: Option<PathBuf>,
    },
    /// 滚动区空白处按下（框选的起点；手势由 main 按修饰键合成）。
    MarqueePressed {
        region: SessionScrollRegion,
        at: super::marquee::AreaPoint,
        gesture: SelectionGesture,
    },
    /// 按着拖动（指针拖出这块区域也报）。
    MarqueeDragged {
        region: SessionScrollRegion,
        at: super::marquee::AreaPoint,
    },
    MarqueeReleased,
    /// 右键一个条目 / 空白处（`at`：窗口里的位置，由 main 按指针位置填）。
    EntryRightClicked {
        path: PathBuf,
        at: super::marquee::AreaPoint,
    },
    BlankRightClicked {
        at: super::marquee::AreaPoint,
    },
    ContextMenuDismissed,
    ContextActionChosen(super::context_menu::MenuAction),
    /// Tondo 版的右键菜单点了一项：对着此刻的选中做（`selection_menu_items`）。
    SelectionActionChosen(super::context_menu::MenuAction),
    /// 改名小框：改字、提交、取消，和改的结果。
    RenameNameChanged(String),
    RenameSubmitted,
    RenameCancelled,
    EntryRenamed {
        result: Result<PathBuf, String>,
    },
    /// 移到回收站完了；有没移成的带着原因。
    EntriesTrashed {
        failure: Option<String>,
    },
    /// 文件夹预览里双击（或回车）了一项。
    PreviewEntryOpened {
        path: std::path::PathBuf,
        kind: file_core::FileKind,
    },
    /// 目录行的展开/收起开关（访达列表语义）。
    EntryExpandToggled {
        path: PathBuf,
    },
    NavigateUp,
    NavigateBack,
    NavigateForward,
    /// Alt+Home：回家目录。
    NavigateHome,
    /// 监视到这个文件夹里有变化（增删改名）。
    DirectoryChanged {
        directory: PathBuf,
    },
    /// F5：重读正在看的位置和展开的文件夹。
    RefreshPressed,
    /// 别的程序拖进来的文件，带着是文件夹还是文件（拖放线程看过）。
    ItemsDropped {
        items: Vec<(PathBuf, file_core::FileKind)>,
    },
    /// 底栏的勾选框：交出去的照片去不去掉拍摄地点。
    PhotoLocationChosen(super::conversion::PhotoLocation),
    /// 从手机接收（侧栏「从手机接收」、二维码面板、服务的进展）。
    PhoneReceive(super::phone_receive::PhoneReceiveMessage),
    ImageSizeChosen(super::conversion::ImageSize),
    /// Ctrl+V；剪贴板读回来了；粘贴的图片存好了（或存不成的原因）。
    PasteRequested,
    ClipboardRead(super::paste::ClipboardOffer),
    PastedImageSaved(Result<PathBuf, String>),
    BreadcrumbActivated {
        target: std::path::PathBuf,
    },
    FilterSelected {
        rule: usize,
    },
    NameInputChanged(String),
    ConfirmPressed,
    DismissPressed,
    /// 转换进度：转完了几个。
    ConversionProgressed {
        finished: usize,
    },
    /// 转换结束（全部成功 / 取消 / 失败）。
    ConversionFinished {
        outcome: super::conversion::ConversionOutcome,
    },
    /// ffmpeg 编码器探测完了（进程里探测一次，发给每个窗口）。
    ConversionEncodersReady(file_core::ConversionEncoderAvailability),
    OverwriteDeclined,
    /// 下拉选择值不在已知规则中（视图与状态不一致的兜底，正常不可达）。
    FilterSelectionIgnored,
    /// 指针进入一个条目（列表、大图、多栏共用）。
    EntryHovered {
        path: PathBuf,
    },
    /// 指针离开一个条目：只在悬停的还是它时清掉。
    EntryHoverLeft {
        path: PathBuf,
    },
    /// Ctrl+A 全选可选中条目（仅 OpenFile 多选模式有意义）。
    SelectAllPressed,
    /// 键盘光标按条挪（↑↓，大图还有 ←→）；Shift 时手势是扩选。语义见 keyboard_nav 子模块。
    ListCursorMoved {
        delta: isize,
        gesture: SelectionGesture,
    },
    /// Home / End。
    ListCursorJumped {
        to_end: bool,
        gesture: SelectionGesture,
    },
    /// PageUp / PageDown。
    ListPageMoved {
        pages: isize,
        gesture: SelectionGesture,
    },
    /// 视图模式切换（导航栏分段按钮）；语义见 view_mode 子模块。
    ViewModeSelected {
        mode: PickerViewMode,
    },
    /// 点了列表的列头：按它排序（三态见 list_sort 子模块）。
    SortColumnClicked {
        column: ListColumn,
    },
    /// Ctrl+H：显示 / 隐藏以 `.` 开头的条目。
    HiddenFilesToggled,
    /// 搜索框：打字、停下（防抖回信带着代数）、回车、清空、Ctrl+F 聚焦。
    SearchInputChanged(String),
    SearchInputStabilized {
        generation: u64,
    },
    SearchSubmitted,
    SearchCleared,
    SearchFocusRequested,
    /// 新建文件夹：打开起名框、改名字、创建、关掉、建好（或建不成）的回信。
    NewFolderStarted,
    NewFolderNameChanged(String),
    NewFolderSubmitted,
    NewFolderCancelled,
    NewFolderCreated {
        result: Result<PathBuf, String>,
    },
    /// type-ahead 字符输入（无 ctrl/alt/command 修饰的字符键）。
    TypeAheadChar {
        ch: char,
    },
    /// 清空 type-ahead 缓冲（Esc 优先级：缓冲非空时先于关窗）。
    TypeAheadReset,
    /// 点击地址栏空白处进入路径编辑（草稿预填当前目录）。
    AddressEditingStarted,
    /// 列表里打了 `/` 或 `~`：进入地址编辑，草稿就是这个字（光标在末尾）。
    AddressEditingStartedWith {
        text: String,
    },
    AddressEditChanged(String),
    AddressEditingSubmitted,
    AddressEditingCancelled,
    /// 防抖停笔回信：携带发请求时的凭据，陈旧（改稿/换目录/退出编辑
    /// 后）回信按凭据拒收。
    AddressSuggestionInputStabilized {
        request: AddressSuggestionRequest,
    },
    /// 补全建议读取结果回信：同样按凭据拒收陈旧结果。
    AddressSuggestionsLoaded {
        request: AddressSuggestionRequest,
        suggestions: Vec<std::path::PathBuf>,
    },
    /// 补全面板行点击：仅当路径仍在当前建议列表中才提交。
    AddressSuggestionSelected {
        path: std::path::PathBuf,
    },
    /// 键盘循环选择建议（↓/↑/Tab/Shift+Tab）。
    MoveSuggestionSelection {
        direction: PathSuggestionDirection,
    },
    /// 键盘补全：选中建议写入草稿并请求下一级建议。
    CompleteSuggestion {
        direction: PathSuggestionDirection,
    },
    /// choices 控件变更（下拉选中/复选开关）：按 id 定位覆写选中值，
    /// 见 choices 子模块；id 不存在静默忽略。
    ChoiceSelected {
        id: String,
        value: String,
    },
    /// 布局探针回信：当帧滚动区布局（含溢出裁决依据）。
    ScrollbarLayoutVerified {
        region: SessionScrollRegion,
        viewport: ScrollbarViewport,
    },
    /// 多栏栏容器（横向，很少滚动）的视口回传，走 on_scroll。
    ScrollbarViewportChanged {
        region: SessionScrollRegion,
        viewport: ScrollbarViewport,
    },
    /// 列表/大图/各栏的位置报告（`report_scroll` 在需要时报告），带此刻在动还是停下：
    /// 在动时先不做缩略图。
    ScrollReported {
        region: SessionScrollRegion,
        viewport: ScrollbarViewport,
        motion: ScrollMotion,
    },
    /// Tondo 版的列表、大图（`lane` 为 `None`）或第几栏这会儿生成了哪几项：照它排缩略图、读扩展属性。
    EntriesShown {
        lane: Option<usize>,
        shown: std::ops::Range<usize>,
    },
    /// 这些条目的扩展属性读完了（读到了标签、文件夹样式或封面才发）。
    EntryAttributesRead {
        paths: Vec<PathBuf>,
    },
    /// 缩略图加载回信（main 层 drain 出队后 Task::perform 的结果）；
    /// key 已不在 in_flight 的迟到回信（换目录后）由会话直接丢弃。
    ThumbnailReady {
        request: ThumbnailRequest,
        /// `Ok(None)`：只读缓存的预览档位请求没命中。
        outcome: Result<Option<CachedThumbnail>, ThumbnailLoadFailed>,
    },
    /// 侧边栏一个来源的数据回来了（窗口打开时各来源分开读）。
    SidebarPartLoaded(Box<super::sidebar::SidebarPart>),
    /// 点击位置/收藏行：导航到对应目录。
    SidebarLocationPressed {
        path: std::path::PathBuf,
    },
    /// 点击垃圾桶行：进入回收站。
    SidebarTrashPressed,
    /// 点击智能文件夹、标签行：整个索引里找。
    SidebarSmartFolderPressed {
        query: String,
    },
    /// 标签行：带着这一支标签的。
    SidebarTagPressed {
        filter: file_search::TagFilter,
    },
    /// 标签行右边的箭头：展开或收起它的下层（`TagTreeRow::key`）。
    SidebarTagFoldToggled {
        key: String,
    },
    SidebarDevicePressed {
        id: desktop_linux::StorageDeviceId,
    },
    SidebarConnectionPressed {
        id: desktop_linux::NetworkConnectionId,
    },
    SidebarDeviceActionFinished {
        id: desktop_linux::StorageDeviceId,
        outcome: Result<bennu_sidebar::SidebarDeviceActionOutcome, String>,
    },
    /// 解锁表单：输入、勾选、提交、取消与回信。
    UnlockPassphraseChanged(bennu_sidebar::Passphrase),
    UnlockRememberToggled(bool),
    UnlockSubmitted,
    UnlockCancelled,
    UnlockFinished {
        id: desktop_linux::StorageDeviceId,
        outcome: Result<desktop_linux::UnlockedStorageDevice, String>,
    },
    SidebarConnectionMountFinished {
        id: desktop_linux::NetworkConnectionId,
        mount_path: Result<std::path::PathBuf, String>,
    },
    /// 侧边栏行悬停变化；None = 离开所有行。
    SidebarHoverChanged {
        entry: Option<SidebarEntryId>,
    },
    /// 指针离开侧栏一行：只在悬停的还是它时清掉。
    SidebarHoverLeft {
        entry: SidebarEntryId,
    },
    /// 拖宽手柄按下：main 层拦截处理（拖宽的指针增量归 main 的指针
    /// 簿记，iced::Point 不进会话层），本臂仅为穷尽兑底。
    SidebarResizeStarted,
    /// 多栏条目点击（视图报裸点击，手势由 main 按修饰键合成）。
    ColumnEntryClicked {
        lane: usize,
        path: PathBuf,
        gesture: SelectionGesture,
    },
    /// 一栏的列表自己认完的选中（同 `EntriesChosen`）：只选了刚点的那一个文件夹时在右边打开它。
    ColumnEntriesChosen {
        lane: usize,
        paths: Vec<PathBuf>,
        cursor: Option<PathBuf>,
    },
    /// 多栏条目双击/Enter 激活。
    ColumnEntryDoubleClicked {
        lane: usize,
        path: PathBuf,
    },
    /// 多栏 ←：焦点退回父栏（光标落在打开原焦点栏的那条目录上）。
    ColumnsBackwardRequested,
    /// 多栏 →：进入焦点栏光标所在目录（光标落新栏首项）。
    ColumnsForwardRequested,
}
