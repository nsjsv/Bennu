use std::path::PathBuf;

use bennu_theme::{AccentColor, ColorSchemePreset, MatugenColors, SystemLook, ThemeMode};
use bennu_ui_types::keyboard;
use bennu_ui_types::{mouse, window, Point};
use desktop_linux::{
    DesktopActivationEvent, DesktopClipboardContent, FileClipboardOperation, StorageDeviceId,
    StorageDeviceSnapshot, TerminalChoice,
};
use file_core::{DirectoryDiscoveryBatch, DirectoryMetadataResolution};
use file_search::{
    SearchPathConfigurationStatus, SearchPathPreferences, SearchServiceStatus,
    VersionedSearchPathPreferences,
};
use tondo_ui::ScrollMotion;

use crate::app::archive_creation::ArchiveCreationMessage;
use crate::app::archive_extraction::ArchiveExtractionMessage;
use crate::app::archive_member_password::{
    ArchiveMemberPasswordAction, ArchiveMemberPasswordMessage,
};
use crate::app::checksum::ChecksumMessage;
use crate::app::convert::ConvertMessage;
use crate::app::finished_operation::FinishedOperation;
use crate::app::updates::UpdateMessage;
use crate::app::{LocatedResults, PlannedLanding, PlannedOperation};
use crate::config::{RenderingGpuPreference, UiLanguageSetting};
use crate::network_connections::NetworkConnectionMessage;
use crate::shortcuts::CaptureSlot;
use crate::sidebar_devices::SidebarDeviceAction;
use crate::thumbnail_cache::ThumbnailLoadOutcome;
use file_operations::QueuedTransfer;

pub(crate) use file_core::{TransferConflictItem, TransferConflictMetadata};

mod deletion;
pub(crate) use deletion::{DestructiveActionConfirmation, FileDeleteAction};
mod file_menu;
pub(crate) use file_menu::{FileContextMenuState, FileMenuPlace, FileMenuTargetKind};
mod landing;
pub(crate) use landing::{FileDropPrompt, LandingFolder, PendingOperation, TransferSources};
mod middle_press;
pub(crate) use middle_press::entry_middle_press_message;
mod startup_plan;
pub(crate) use startup_plan::{
    ClassifiedStartupSession, LoadedStateDatabase, StartupDirectoryAvailability,
    StartupDirectoryValidationRequest, StartupEnvironment, StartupSessionPlan,
    StartupSessionPlanRequest, StartupSessionSource,
};
mod transfer_conflict;
pub(crate) use transfer_conflict::{
    TransferConflictChoice, TransferConflictMode, TransferConflictState,
};
mod address_bar;
pub(crate) use address_bar::{
    displayed_address_directory, AddressEditingSession, AddressEditingSessionId,
    AddressSuggestionRequest, PaneAddressEditingSession,
};
pub(crate) use bennu_preview::formatting::invalid_entry_name_label;
mod browser_panes;
mod directory_listing;
pub(crate) use browser_panes::{
    empty_directory_entry_snapshot, outermost_paths, pane_entry, AwaitedEntries, BrowserPane,
    BrowserPaneId, BrowserPaneLayout, BrowserTab, BrowserViewMode, ColumnBrowserViewport,
    DirectoryCollectionPhase, DirectoryEntrySnapshot, DirectoryLoadFailure, DirectoryLoadRequest,
    DirectoryMetadataLoadContext, DirectoryMetadataLoadFailure, DirectoryMetadataLoadRequest,
    DirectoryOrderPhase, EntryEdit, ExpandedDirectory, ExpandedDirectoryLoadRequest,
    ExpandedDirectoryStatus, OperationTargets, SelectedItem, SelectedPaths, SelectionChange,
    SelectionEditEffect, SelectionMark, SplitAxis, SplitRegion,
};
pub(crate) use browser_panes::{
    index_by_path, next_content_revision, path_hash, release_in_background, run_end,
};
pub(crate) use directory_listing::{
    ListingResortRequest, ListingSource, PrebuiltDirectoryDiscovery, ResortReason,
};
mod path_migration;
mod split_layout;
pub(crate) use split_layout::{SPLIT_DIVIDER_WIDTH, SPLIT_MIN_PANE_SIZE, SPLIT_PORTION_TOTAL};
mod trash;
pub(crate) use trash::{
    LoadedTrash, TrashRefreshCompletionDecision, TrashRefreshRequest, TrashRefreshState,
};
mod selection;
pub(crate) use selection::ListSelection;
mod list_view_preferences;
pub(crate) use list_view_preferences::{
    list_column_kind_config_value, list_column_kind_from_config_value, ListColumnConfig,
    ListColumnKind, ListSortPreference, ListViewPreferences,
};
mod folder_displays;
pub(crate) use folder_displays::{
    FolderDisplay, FolderDisplayMessage, FolderDisplays, RememberedPlace, SortChoice,
};
mod file_grouping;
pub(crate) use file_grouping::{
    date_group_key, dynamic_size_buckets, kind_category_group_key, name_initial_group_key,
    size_group_bucket_index, FileGroupDescriptor, FileGroupKey, FileGroupRailEntry,
    FileGroupingMode,
};
mod list_directory_summary;
pub(crate) use list_directory_summary::{
    FolderSummaries, ListDirectorySizeDisplayMode, ListDirectorySummary, ListDirectorySummaryCache,
    ListDirectorySummaryLoadRequest, RecursiveTotalSize,
};
mod clipboard_batch;
pub(crate) use clipboard_batch::ClipboardBatch;
mod path_batch;
pub(crate) use path_batch::{folder_and_name, PathBatch};
mod prepared_paths;
pub(crate) use prepared_paths::PreparedPaths;
mod file_entry_content_modifier;
pub(crate) use file_entry_content_modifier::FileEntryContentModifier;
mod advanced_new_folder;
pub(crate) use advanced_new_folder::{
    AdvancedNewFolderMessage, AdvancedNewFolderMode, AdvancedNewFolderState, CreatedEntryAfter,
    NestedParentListing, PlannedFolderStatus,
};
mod convert;
pub(crate) use convert::{
    extra_args_message, AdvancedChoices, AudioConvertOptions, AudioEdit, ConversionSettings,
    ConvertDefaults, ConvertEdit, ConvertInputError, ConvertPage, ConvertPreset, ConvertScene,
    ConvertSource, ConvertState, ConvertibleMediaKind, ImageConvertOptions, ImageEdit, Knob,
    KnobControl, KnobGroup, KnobGroupKind, KnobRow, MediaOptions, MediaSection, PresetEdit,
    PresetNameProblem, PresetNaming, PresetPanel, QualityChoice, QualityControl, QualitySelection,
    ResizeChoice, ResizeSelection, SectionEdit, SizeUnit, SourceGroup, VideoClip,
    VideoConvertOptions, VideoEdit, VideoTarget, AUDIO_TARGET_FORMATS, CONVERT_SCENES, FPS_CHOICES,
    IMAGE_TARGET_FORMATS, QUALITY_PRESETS, RESIZE_PERCENT_CHOICES, SIZE_UNITS,
};
mod batch_rename;
pub(crate) use batch_rename::{
    fill_name_template, split_file_name, BatchRenameCaseRule, BatchRenameExtensionMode,
    BatchRenameInsertMode, BatchRenameInsertRule, BatchRenameMessage, BatchRenamePreviewStatus,
    BatchRenameRandomMode, BatchRenameRemoveClass, BatchRenameRemoveMode, BatchRenameRemoveRule,
    BatchRenameReplaceRule, BatchRenameReplaceScope, BatchRenameRule, BatchRenameRuleKind,
    BatchRenameRuleParams, BatchRenameSequenceRule, BatchRenameSliceMode, BatchRenameSliceRule,
    BatchRenameSortMode, BatchRenameSources, BatchRenameState, BatchRenameTemplateToken,
    ShownBatchRename,
};
mod properties;
pub(crate) use properties::{
    FilePropertiesAggregateSnapshot, FilePropertiesDirectoryContents,
    FilePropertiesDirectoryContentsState, FilePropertiesFileDetails, FilePropertiesIdentity,
    FilePropertiesKindDetails, FilePropertiesLoadState, FilePropertiesLookup,
    FilePropertiesMessage, FilePropertiesOwner, FilePropertiesPermissionAccess,
    FilePropertiesPermissionBaseline, FilePropertiesPermissionClass,
    FilePropertiesPermissionUpdate, FilePropertiesPermissionWriteOutcome,
    FilePropertiesPermissions, FilePropertiesPresentation, FilePropertiesRequest,
    FilePropertiesReread, FilePropertiesSnapshot, FilePropertiesState, FilePropertiesTargetSet,
    PermissionBatchOutcome, PermissionChange, PermissionHolders, PermissionSpread,
};
// 纯搬移：SQLite 预览模型类型已下沉 bennu-preview，此处 re-export 维持
// crate::model::SqlitePreviewMessage 等既有调用路径不变。
// 纯搬移：预览聚合模型已下沉 bennu-preview，此处 re-export 维持
// crate::model::PreviewState 等既有调用路径不变。
pub(crate) use bennu_preview::preview::{
    ImagePreviewContent, PreviewContent, PreviewSize, PreviewState, PreviewWindowProfile,
    RemotePreviewCacheFinished, RemotePreviewCacheMessage,
};
// 纯搬移：视口模型已下沉 bennu-preview，此处 re-export 维持 crate::model:: 调用路径。
pub(crate) use bennu_preview::image_preview_viewport::{
    ImageViewports, PreviewImageViewportMessage,
};
// 预览子系统自有消息类型（命令层/状态机的输出契约）经此 re-export，
// 宿主经 Message::Preview 单一包裹变体路由。
pub(crate) use bennu_preview::preview_message::PreviewMessage;
mod settings;
pub(crate) use settings::{SettingsCategory, SettingsReset, SettingsSubpage};
mod context_menu_items;
mod context_menu_layout;
#[cfg(test)]
mod context_menu_layout_tests;
mod menu_buttons;
pub(crate) use bennu_theme::window_controls::{
    WindowControlKind, WindowControlPlacement, WindowControlSide, WindowControlVisibility,
    WindowControlsConfig,
};
pub(crate) use context_menu_items::{FileAreaMenuItem, TrashMenuItem};
pub(crate) use context_menu_layout::{
    ContextMenuLayoutConfigValues, ContextMenuPreferences, ContextMenuSettingsPage,
    ContextMenuSettingsRow, FileEntryMenuEntry, MenuButtonConfigValues, SelectionMenuAvailability,
    CONTEXT_MENU_SETTINGS_PAGES,
};
pub(crate) use menu_buttons::MenuButtons;
mod application_logs;
pub(crate) use application_logs::{
    ApplicationLogEntry, ApplicationLogLevel, ApplicationLogRequest, ApplicationLogSource,
    ApplicationLogViewState, APPLICATION_LOG_ENTRY_LIMIT, APP_JOURNAL_IDENTIFIER,
    SEARCH_JOURNAL_IDENTIFIER,
};
// 日志细节的脱敏与限长由 file-core 提供（文件操作队列也要用），主程序各处沿用此路径。
pub(crate) use file_core::log_detail::{
    bounded_application_log_message, sanitized_application_log_detail,
};
pub(crate) mod search;
pub(crate) use search::{
    DirectoryFallbackOutcome, FoundEntries, IndexedSearchOutcome, IndexedSearchRequest,
    InputHistory, LastSearchScope, SearchDateField, SearchDatePreset, SearchDirectoryScope,
    SearchEntryTypePreset, SearchFilterPick, SearchFilterPresetState, SearchHistory,
    SearchHistoryInteraction, SearchHitDetail, SearchInputStabilizationRequest,
    SearchInputStabilizationSubject, SearchResultCompletion, SearchRunId, SearchSizePreset,
    SearchWorkspaceSessionId, SearchWorkspaceState, SEARCH_RESULT_TOTAL_LIMIT,
};
mod search_service;
pub(crate) use search_service::{
    IndexPower, SearchEndpointState, SearchPathConfigureRequest, SearchPathEntryKind,
    SearchServiceDiagnostic, SearchServiceDiagnosticKind, SearchServiceIncident,
    SearchServiceIncidentState, SearchServiceRecoveryAction, SearchServiceRecoveryState,
    SearchServiceState, SearchServiceStatusRequest,
};
mod session;
pub(crate) use session::{
    pane_session_from_live, snapshot_from_stored, snapshot_to_stored, tab_session_from_live,
    BrowserPaneSession, BrowserSessionSnapshot, BrowserTabSession, SavedBrowserSession,
};
mod file_drop;
pub(crate) use file_drop::{FileDropTarget, TabDropDestination, TabFileDropTarget};
mod drag;
pub(crate) use drag::{PulledTab, SidebarBookmarkDropSlot};

#[derive(Debug, Clone)]
pub(crate) enum Message {
    StartupEnvironmentLoaded(Box<StartupEnvironment>),
    /// 预览子系统的全部消息（命令层、订阅、状态机、面板共用的 PreviewMessage）：
    /// 宿主只有这一个入口，不再有同义的散装变体。
    Preview(PreviewMessage),
    /// 画廊里提前读的一张有结果了：第几次读的。
    GalleryNeighbourRead(
        u64,
        Result<bennu_preview::original_image_preview::OriginalImagePreview, String>,
    ),
    TerminalPanel(crate::terminal_panel::TerminalPanelMessage),
    SidebarLocationsLoaded(Vec<SidebarLocation>),
    SidebarDevicesLoaded(StorageDeviceSnapshot),
    /// 设备、挂载或网络位置变了：重新加载侧栏设备和网络位置状态。
    StorageChanged,
    SidebarDevicePressed(StorageDeviceId),
    SidebarDeviceMiddlePressed(BrowserPaneId, StorageDeviceId),
    SidebarDeviceActionSelected(StorageDeviceId, SidebarDeviceAction),
    SidebarDeviceActionFinished(
        StorageDeviceId,
        Result<bennu_sidebar::SidebarDeviceActionOutcome, String>,
    ),
    EncryptedUnlock(crate::app::encrypted_unlock::EncryptedUnlockMessage),
    NetworkAddress(crate::app::network_address::NetworkAddressMessage),
    NetworkNeighborhood(crate::app::network_neighborhood::NetworkNeighborhoodMessage),
    AdminFolder(crate::app::admin_folders::AdminFolderMessage),
    Shelf(crate::app::shelf::ShelfMessage),
    NetworkConnection(NetworkConnectionMessage),
    StateDatabaseLoaded(Result<LoadedStateDatabase, String>),
    DirectoryDiscoveryBatch(DirectoryLoadRequest, DirectoryDiscoveryBatch),
    DirectoryEntriesReady(
        DirectoryLoadRequest,
        Result<PrebuiltDirectoryDiscovery, DirectoryLoadFailure>,
    ),
    DirectoryMetadataResolved(
        DirectoryMetadataLoadRequest,
        Result<DirectoryMetadataResolution, DirectoryMetadataLoadFailure>,
    ),
    /// 后台算好的根层分组键（见 `compute_stale_root_groups`）。
    RootGroupKeysComputed(BrowserPaneId, crate::root_groups::RootGroupKeys),
    /// 后台看好的：选中的合起来是什么（见 `look_at_many_chosen`）。
    SelectionTraitsComputed(crate::app::ComputedTraits),
    /// 后台数好的状态栏统计（见 `count_stale_directory_totals`）。
    DirectoryTotalsCounted(BrowserPaneId, crate::directory_totals::DirectoryTotalsState),
    /// 后台按文件信息排好的列表；信息还没齐时没有（见 `resort_listing_command`）。
    ListingResorted(
        ListingResortRequest,
        Option<crate::commands::ResortedListing>,
    ),
    TrashLoaded(u64, Result<LoadedTrash, String>),
    TrashWarningsToggled,
    OpenFileFinished(PathBuf, Result<(), String>),
    OpenWith(crate::app::open_with::OpenWithMessage),
    OpenTerminalFinished(Result<(), String>),
    NewWindowOpenFinished(Result<(), String>),
    FileProperties(FilePropertiesMessage),
    FileOperationProgressed(u64, file_operations::FileOperationProgressUpdate),
    /// 复制、移动传入目标目录的条目（占位行）变了。
    FileOperationIncomingChanged {
        task_id: u64,
        changes: Vec<file_operations::TransferEntrySnapshot>,
    },
    FileOperationScanned {
        task_id: u64,
        scanned_items: usize,
    },
    /// 跨盘移动拷完了，在等目标盘写完。
    FileOperationFlushing(u64),
    /// 目标盘放不下：任务停着等回答。
    FileOperationSpaceShortage {
        task_id: u64,
        shortage: file_core::SpaceShortage,
    },
    SpaceShortageAnswered(crate::app::space_shortage::SpaceShortageAnswer),
    FileOperationMovesRenamed {
        moves: Vec<file_operations::CompletedTransfer>,
    },
    /// 改名做完了的一批：打开着的、选着的跟着换路径。
    PathsMigrated(file_operations::CompletedPathMigrations),
    /// 撤销、重做的下一步算好了。
    HistoryReplayAdvanced(Box<crate::operation_history::ReplayAdvance>),
    FileOperationFinished(u64, Box<FinishedOperation>),
    /// 状态库有写入（或刚开始监视）：看看别的进程是否改了设置。
    StateDatabaseChanged,
    /// 重读的设置（别的 Bennu 进程可能改过）。
    StoredUserPreferencesRead(Result<crate::config::UserPreferences, String>),
    /// 每个文件夹自己的视图、排序、分组。
    FolderDisplay(FolderDisplayMessage),
    /// 右键菜单里要改这篇 Markdown。
    EditArticleRequested(PathBuf),
    /// 预览窗口换成了编辑窗口。
    ArticleOpened,
    ArticleClosed,
    /// 这个文件改不了，为什么。
    ArticleRefused(PathBuf, String),
    DesktopNotificationPublished(Result<(), String>),
    FileOperationIndicatorPressed,
    /// 在弹出的任务列表外面按了（Tondo 画的窗口）：收起。按在左下角那一条上时它自己先开关了一次，这里只收不开。
    FileOperationListDismissed,
    FileOperationPauseToggled(u64),
    FileOperationCancelRequested(u64),
    FileOperationDetailsCopyRequested(u64),
    /// 点做完的任务行：去结果所在的地方看。
    FileOperationLandingOpened(u64),
    /// 失败的任务再试一次（只做没做成的部分）。
    FileOperationRetryRequested(u64),
    FileOperationClearRequested(u64),
    FileOperationClearFinishedRequested,
    ThumbnailLoaded(ThumbnailLoadOutcome),
    /// 文件区的右键菜单打开了：读选中的有哪些标签，菜单里「标签」要勾。
    FileMenuOpened,
    /// 在列表上按了右键，菜单对着这几项（空的是空白处）；分栏里带着是哪一栏。
    MenuTargeted(BrowserPaneId, Option<PathBuf>, ListSelection),
    /// 点了文件菜单里的一项（跟着就是那一项的事）、文件菜单收起了。
    FileMenuActed,
    FileMenuClosed,
    Tags(crate::app::tags::TagMessage),
    /// 刚读完的一批显示着的条目里有带标签、文件夹样式的（已写进条目里）：界面要重画。
    EntryAttributesFound,
    /// 看过了大图里的几个文件夹里面有什么照片。
    FolderPhotosSeen(Vec<(Vec<crate::app::folder_photos::PhotoInside>, PathBuf)>),
    /// 照片墙上离看得见的最近的一批看过长宽比了（已写进条目里）。
    PhotoShapesRead(Vec<file_core::DirectoryEntry>),
    /// 侧栏收藏、路径栏上的文件夹读到的样式（没有样式的也在里面）。
    FolderStylesRead(Vec<(std::path::PathBuf, file_core::FolderStyle)>),
    GitStatus(crate::app::git_status::GitStatusMessage),
    ListDirectoryToggled(BrowserPaneId, PathBuf),
    /// 详细列表、图标网格自己认完点、Ctrl 点、Shift 点、框选、方向键以后选中的那几项（Tondo 画的列表，项见
    /// `FileBrowser::list_items`）。
    ListSelectionChosen(BrowserPaneId, ListSelection),
    /// 点了列头（Tondo 画的列表）：按这一列排，已经按它排着就换方向。
    ListSortColumnChosen(BrowserPaneId, ListColumnKind),
    /// 拖着列头之间的缝（Tondo 画的列表）：各列要多宽，先不存。
    ListColumnsResized(Vec<(ListColumnKind, f32)>),
    /// 拖完松开：各列最后多宽，存下来。
    ListColumnsResizeChosen(Vec<(ListColumnKind, f32)>),
    /// 分栏里一栏选中的换成了哪些（空白处是空的），或者右键菜单对着哪些：哪一栏（它列的是哪个文件夹），它里面的哪些。只标
    /// 出来，不开也不收右边的栏。
    ColumnMarked(BrowserPaneId, PathBuf, ListSelection),
    /// 分栏里那一栏选中的定下来了（点了松开、方向键挪过去的）：右边的栏照它开、收。
    ColumnChoiceSettled(BrowserPaneId, PathBuf),
    /// 文件区空白处双击了：做设置里选的那件事。
    BlankDoubleClicked(BrowserPaneId),
    /// 图标网格看得见的是哪几项（有就地展开的文件夹时好几段）。
    GridShown(BrowserPaneId, Vec<std::ops::Range<usize>>, ScrollMotion),
    /// 拖着的东西放到了这里：读出来的内容（文件是 `file://` 地址原样）或者没收成的原因，和是不是自己窗口里拖出来的。
    Dropped(FileDropTarget, tondo::Dropped, tondo::DragOrigin),
    /// 别的程序拖来放下的文件，地址解好了。
    DroppedPathsRead(FileDropTarget, Result<Vec<PathBuf>, String>),
    /// 这个窗格看着的地方读不了，按了「重试」。
    PaneReloadRequested(BrowserPaneId),
    /// 窗格里的文件列表拿到了键盘焦点（点进去、Tab 进来，Tondo 画的窗口）：它成了活动的窗格。
    PaneFocused(BrowserPaneId),
    /// 拖着文件在窗格里的这个文件夹上停了半秒（Tondo 画的窗口）：打开它接着往里拖。
    DragRestedOnFolder(BrowserPaneId, PathBuf),
    ListColumnVisibilityToggled(ListColumnKind),
    /// 拖列头换了先后：前一个挪到后一个前面，没有后一个是挪到最后。
    ListColumnMoved(ListColumnKind, Option<ListColumnKind>),
    ListDirectorySummaryLoaded(
        ListDirectorySummaryLoadRequest,
        Result<ListDirectorySummary, String>,
    ),
    EntryHovered(BrowserPaneId, PathBuf),
    EntryHoverCleared(BrowserPaneId, PathBuf),
    SidebarBookmarkAddRequested(PathBuf),
    SidebarBookmarkDeleteRequested(PathBuf),
    /// 侧栏里拖着换了先后。
    SidebarArranged(crate::app::SidebarArrangement),
    /// 点了侧栏一组的小标题：收起、展开。
    SidebarSectionFoldToggled(bennu_sidebar::SidebarSection),
    /// 侧栏里点了一个智能文件夹（它存的 `f:` 写法）。
    SmartFolderOpened(String),
    SmartFolderRemoved(String),
    /// 拖着侧栏的边（Tondo 画的窗口）：侧栏要多宽，先不存。
    SidebarWidthDragged(f32),
    /// 拖完松开：侧栏最后多宽，存下来。
    SidebarWidthChosen(f32),
    RightDock(crate::app::right_dock::RightDockMessage),
    Toolbar(crate::app::toolbar::ToolbarMessage),
    /// 任务面板里点了「撤销」「撤回到这里」：按顺序撤这么多条。
    UndoFileOperations(usize),
    InfoPanel(crate::app::info_panel::InfoPanelMessage),
    DockHover(crate::app::dock_hover::DockHoverMessage),
    FolderTree(crate::app::folder_tree::FolderTreeMessage),
    /// 拖着标签分屏、拖着工具栏的项：指针到了主窗口里的哪儿。
    PointerDragged(Point),
    /// 上面拖着的放下了。
    PointerDropped,
    KeyboardModifiersChanged(keyboard::Modifiers),
    KeyboardKeyPressed {
        /// 按的是哪个键，不算 Shift 这些修饰：快捷键按它认。
        key: keyboard::Key,
        /// 这个键按出来的是什么：Shift、AltGr、键盘布局都算进去，只有 Ctrl 不算。终端按它打字。
        modified_key: keyboard::Key,
        modifiers: keyboard::Modifiers,
    },
    /// 找到的重复文件（多出来的副本）：还在这个文件夹里就选中。
    DuplicatesFound {
        folder: PathBuf,
        copies: Vec<PathBuf>,
    },
    /// 分屏的两侧比完了：还看着那两个文件夹就把不一样的选中。
    SidesCompared(Box<crate::app::side_comparison::ComparedSides>),
    /// 字母层停了 1 秒：打字跳转的缓冲、vim 待定的第一个键和 `/` 跳转到期作废（底栏那段字
    /// 跟着消失）。
    LetterInputDeadlinePassed,
    LetterModeSelected(crate::shortcuts::LetterMode),
    SuperBoxDefaultModeSelected(crate::super_box::BoxMode),
    SuperBoxFoundInColumnsSelected(crate::super_box::FoundInColumns),
    ShortcutCaptureStarted(crate::shortcuts::ShortcutTarget, CaptureSlot),
    ShortcutCaptureCanceled,
    /// 设置窗口录到的键；`None` 是不能绑的键。
    ShortcutKeyRecorded(Option<crate::shortcuts::KeyPress>),
    ShortcutCapturedKeyRemoved,
    ShortcutBindingReset(crate::shortcuts::ShortcutTarget),
    GlobalErrorNotificationDismissed(u64),
    /// 「已移到回收站 · 撤销」那一条停够了。
    UndoOfferPassed(u64),
    DismissFloating,
    ArchiveCreation(ArchiveCreationMessage),
    Convert(ConvertMessage),
    Launcher(crate::app::launcher_editing::LauncherMessage),
    /// 打开「选择图标」窗口。
    IconPickerRequested(crate::app::icon_picker::IconUse),
    IconPicker(crate::app::icon_picker::IconPickerMessage),
    Program(crate::app::programs::ProgramMessage),
    Action(crate::app::actions::ActionMessage),
    SuperBox(crate::app::SuperBoxMessage),
    Checksum(ChecksumMessage),
    ArchiveExtraction(ArchiveExtractionMessage),
    /// 成员密码弹窗的内部流转(输入/提交/Open 重试终态)。
    ArchiveMemberPassword(ArchiveMemberPasswordMessage),
    /// 成员提取队列失败/双击物化失败判定为密码问题:请求打开密码弹窗。
    ArchiveMemberPasswordRequested {
        action: ArchiveMemberPasswordAction,
        invalid_retry: bool,
    },
    BatchRename(BatchRenameMessage),
    AdvancedNewFolder(AdvancedNewFolderMessage),
    /// 本地文件传输:二维码下载会话、LocalSend 直推、接收确认与设置。
    Transfer(crate::app::transfer::TransferMessage),
    DeleteSelectedPermanently,
    ContextMenuPreviewExpansionChanged(Option<FileAreaMenuItem>),
    DestructiveActionConfirmed,
    DestructiveActionCanceled,
    AuxiliaryWindowCloseRequested(window::Id),
    AuxiliaryWindowResized(window::Id, f32, f32),
    /// 主窗口排出来的大小变了（按此刻的界面缩放）。
    MainWindowLaidOut(bennu_ui_types::Size),
    WindowFocused(window::Id),
    WindowUnfocused(window::Id),
    SideWindowFocused(crate::tondo_windows::SideWindow),
    SideWindowUnfocused(crate::tondo_windows::SideWindow),
    /// 在主窗口任何地方按下了左键（哪个控件接了都算）：收起提示条，关掉没固定的预览窗口。
    MainWindowPressed,
    /// 任一窗口里松开左键：结束进行中的拖拽（被控件捕获时只结束标签拖拽）。
    AddressEditingRequested(BrowserPaneId),
    BreadcrumbSegmentPressed(BrowserPaneId, PathBuf),
    /// 点开了地址栏里这个文件夹后面的箭头；里面的文件夹读到了，读不了是 `None`。
    CrumbFoldersOpened(PathBuf, PathBuf),
    CrumbFoldersRead(PathBuf, Option<Vec<crate::folder_tree::FolderNode>>),
    AddressDraftChanged(BrowserPaneId, String),
    AddressEditingSubmitted(BrowserPaneId),
    AddressSuggestionSelected(BrowserPaneId, PathBuf),
    AddressSuggestionInputStabilized(AddressSuggestionRequest),
    AddressSuggestionsLoaded(AddressSuggestionRequest, Vec<PathBuf>),
    SearchInputChanged(String),
    SearchInputStabilized(SearchInputStabilizationRequest),
    SearchSubmitted,
    SearchInputFocusChanged(bool),
    SearchHistoryKeywordSelected(String),
    SearchHistoryKeywordRemoved(String),
    SearchHistoryCleared,
    SearchFilterPicked(SearchFilterPick),
    SearchEntryTypeToggled(SearchEntryTypePreset),
    /// 筛选栏「标签」里勾或取消一个标签（都要有）。
    SearchTagToggled(file_search::TagFilter),
    SearchRegexToggled,
    SearchCustomExtensionsChanged(String),
    SearchDateFieldSelected(SearchDateField),
    SearchCustomSizeMinChanged(String),
    SearchCustomSizeMaxChanged(String),
    SearchFiltersReset,
    SearchWorkspaceClosed,
    SearchResultsLoaded(IndexedSearchRequest, IndexedSearchOutcome),
    SearchScopeRootValidated(
        IndexedSearchRequest,
        file_search::SearchQuery,
        tokio_util::sync::CancellationToken,
        bool,
    ),
    SearchDirectoryBatchLoaded(SearchRunId, FoundEntries),
    SearchDirectoryFinished(SearchRunId, DirectoryFallbackOutcome),
    SearchOpenContainingDirectory(PathBuf),
    LookedAt(crate::app::look_first::LookedAt),
    SearchServiceEnsured(
        SearchServiceStatusRequest,
        Result<SearchServiceStatus, SearchServiceDiagnostic>,
    ),
    SearchServiceStatusRefreshRequested,
    /// 设置「索引」页的总开关：开着时先弹确认，关着时直接开。
    SearchIndexSwitchPressed,
    SearchIndexTurnOffCanceled,
    SearchIndexTurnOffConfirmed,
    /// 停服务、删库的结果。
    SearchIndexTurnedOff(Result<(), String>),
    SearchServiceStatusLoaded(
        SearchServiceStatusRequest,
        Result<SearchServiceStatus, SearchServiceDiagnostic>,
    ),
    SearchPathConfigurationLoaded(
        Result<
            (
                VersionedSearchPathPreferences,
                SearchPathConfigurationStatus,
            ),
            SearchServiceDiagnostic,
        >,
    ),
    SearchPathConfigurationApplied(
        Result<
            (
                VersionedSearchPathPreferences,
                SearchPathConfigurationStatus,
            ),
            SearchServiceDiagnostic,
        >,
    ),
    SearchDirectoryFallbackConfigurationLoaded(
        SearchRunId,
        String,
        Result<SearchPathPreferences, String>,
    ),
    SearchPathInputChanged(SearchPathEntryKind, String),
    SearchPathInputCommitted(SearchPathEntryKind),
    SearchPathDirectoryChooserPressed(SearchPathEntryKind),
    SearchPathDirectoryChosen(SearchPathEntryKind, Result<Option<PathBuf>, String>),
    SearchPathEntryRemoved(SearchPathEntryKind, PathBuf),
    BusiestDirectoriesLoaded(Result<file_search::BusiestDirectories, String>),
    /// 索引页「变化最多的文件夹」里点了排除。
    BusyFolderExcluded(PathBuf),
    SearchPathConfigurationRetryPressed,
    SearchServiceRestartRequested,
    SearchServiceForceRestartPressed,
    /// 强制重启的确认框里点了取消、按了 Esc。
    SearchServiceForceRestartCanceled,
    SearchServiceRecoveryFinished(
        SearchServiceRecoveryAction,
        Result<SearchServiceStatus, SearchServiceDiagnostic>,
    ),
    SearchServiceIncidentDetailsToggled(SearchServiceDiagnosticKind),
    SearchServiceIncidentDetailsCopyRequested(SearchServiceDiagnosticKind),
    SystemLookChanged(SystemLook),
    SystemIconThemeChanged(std::sync::Arc<desktop_linux::IconTheme>),
    /// 画到了用户选的主题图标，手上还没有主题。
    IconThemeWanted,
    MatugenColorsUpdated(Result<Option<MatugenColors>, String>),
    /// 存成功时带着写下的那份设置。
    UserPreferencesSaved(Result<crate::config::UserPreferences, String>),
    AppConfigSaved(Result<crate::config::AppConfig, String>),
    ColumnWidthOverrideSaved(Result<(), String>),
    ExpandedDirectoryDiscoveryBatch(ExpandedDirectoryLoadRequest, DirectoryDiscoveryBatch),
    ExpandedDirectoryEntriesReady(
        ExpandedDirectoryLoadRequest,
        Result<PrebuiltDirectoryDiscovery, DirectoryLoadFailure>,
    ),
    ObservedDirectoryChanges(file_core::DirectoryEntryChanges),
    SettingsOpened,
    SettingsCategorySelected(SettingsCategory),
    /// 搜到了，跳到这一类里的这一处。
    SettingSought(crate::tondo_windows::SettingsDestination),
    /// 用 Tondo 画的窗口被关掉了：窗口管理器的关闭、它自己的关闭按钮。
    SideWindowClosed(crate::tondo_windows::SideWindow),
    /// 用 Tondo 画的窗口里控件没用掉的键（Esc、快捷键）。
    SideWindowKey(crate::tondo_windows::SideWindow, crate::shortcuts::KeyPress),
    /// 要开设置窗口时量到的：主窗口所在屏幕多大（主窗口的逻辑像素，已含界面字号的放大；量不到是 `None`），
    /// 设置窗口在各块屏幕上记住的大小。
    SettingsWindowPlaced {
        screen: Option<(f32, f32)>,
        remembered: Vec<bennu_state::StoredWindowSize>,
    },
    /// 用户拖了设置窗口的大小（放大前的逻辑像素）：关的时候记下来。
    SettingsWindowResized((u32, u32)),
    SettingsWindowSizeSaved(Result<(), String>),
    SettingsSubpageOpened(SettingsSubpage),
    SettingsSubpageClosed,
    AboutRepositoryLinkPressed,
    TroubleshootingInfoCopyRequested,
    TroubleshootingInfoGathered(String),
    WebPageOpened(Result<(), String>),
    Update(UpdateMessage),
    ContextMenuSettingsPageSelected(ContextMenuSettingsPage),
    ContextMenuSettingsItemToggled {
        page: ContextMenuSettingsPage,
        index: usize,
    },
    /// 设置里拖着换了先后：布局里第 `from` 项挪到第 `to` 个位置。
    ContextMenuSettingsItemMoved {
        page: ContextMenuSettingsPage,
        from: usize,
        to: usize,
    },
    /// 设置里改了这个菜单最上面的横按钮：现在是这几个。
    ContextMenuButtonsChanged {
        page: ContextMenuSettingsPage,
        buttons: MenuButtons,
    },
    ContextMenuButtonNamesToggled(bool),
    /// 设置里点了恢复默认：先开确认框。
    SettingsResetRequested(SettingsReset),
    /// 确认框里确认、取消（确认的是开着的那一个）。
    SettingsResetConfirmed,
    SettingsResetCanceled,
    ThemeModeSelected(ThemeMode),
    ColorSchemePresetSelected(ColorSchemePreset),
    AccentColorSelected(AccentColor),
    WindowControlVisibilityToggled(WindowControlKind),
    /// 设置里的标题栏预览上拖完一个按钮：放到 `side`，排在 `before` 前面（`None` 排在这一边最后）。
    WindowControlPlaced {
        kind: WindowControlKind,
        side: WindowControlSide,
        before: Option<WindowControlKind>,
    },
    WindowControlsReset,
    SidebarStyleSelected(bennu_theme::window_controls::SidebarStyle),
    /// 拖着「窗口透明度」的滑杆：窗口马上跟着变，松手才存。
    WindowTransparencyChanged(bennu_theme::window_controls::WindowTransparency),
    CornerRoundnessChanged(bennu_theme::window_controls::CornerRoundness),
    /// 透明度、圆角的滑杆松手了。
    WindowStyleSettled,
    FileIconStyleSelected(bennu_theme::file_icons::FileIconStyle),
    ApplicationLogsRefreshRequested,
    ApplicationLogsLoaded(
        ApplicationLogRequest,
        Result<Vec<ApplicationLogEntry>, String>,
    ),
    ApplicationLogThresholdSelected(ApplicationLogLevel),
    ShowHiddenFilesToggled,
    ListDirectorySizeDisplayModeToggled,
    GpuUseSelected(bennu_tondo::GpuUse),
    HandPointerOnControlsToggled,
    AnimationsToggled,
    VisibleColumnCountSelected(usize),
    ColumnWidthAdjustModeSelected(crate::config::ColumnWidthAdjustMode),
    BlankDoubleClickSelected(crate::config::BlankDoubleClick),
    NetworkListThumbnailDownloadsToggled,
    SearchContentIndexingToggled,
    PreviewSizeLimitInputChanged(usize, String),
    PreviewSizeLimitInputCommitted(usize),
    PreviewAutoCloseSelected(crate::config::PreviewAutoClose),
    PreviewDirectoryExpandLevelsInputChanged(String),
    PreviewDirectoryExpandLevelsInputCommitted,
    PreviewExtensionInputChanged(usize, String),
    PreviewExtensionInputCommitted(usize),
    PreviewExtensionExpandToggled(usize),
    PreviewExtensionRemoved(usize, String),
    LanguageSettingSelected(UiLanguageSetting),
    StartupLocationPolicySelected(crate::config::StartupLocationPolicy),
    LaunchWindowPolicySelected(crate::config::LaunchWindowPolicy),
    StartupSessionClassified(ClassifiedStartupSession),
    StartupCustomDirectoryInputChanged(String),
    StartupCustomDirectoryCommitted,
    StartupCustomDirectoryValidated(
        StartupDirectoryValidationRequest,
        StartupDirectoryAvailability,
    ),
    BrowserSessionSaved(Result<(), String>),
    BrowserSessionSaveDelayElapsed,
    ApplicationWindowClosed(window::Id),
    ApplicationShutdownPersisted(Result<(), String>),
    TerminalEmulatorSelected(TerminalChoice),
    TerminalShellSelected(String),
    RenderingGpuPreferenceSelected(RenderingGpuPreference),
    RestartRequested,
    RestartNoticeDismissed,
    ShortcutHelp(crate::app::shortcut_help::ShortcutHelpMessage),
    InstalledFontsRead(std::sync::Arc<bennu_theme::font_families::InstalledFonts>),
    InstalledTerminalsRead(Vec<desktop_linux::InstalledTerminal>),
    FontSelected(crate::app::font_settings::FontRole, String),
    /// 设置里选了正文字号（像素）。
    TextSizeSelected(u16),
    /// 浏览内容区上的 Ctrl+滚轮：调那种视图的密度档（普通滚轮在滚动控件里自己滚，不经过应用）。
    ViewDensityWheel(BrowserViewMode, mouse::ScrollDelta),
    ColumnScrolled(BrowserPaneId, PathBuf, f32, f32, ScrollMotion),
    /// 列表滚动位置(`report_scroll` 只在应用需要时报告:越过已排行的余量、
    /// 有输入、停下):offset_y 为内容偏移,viewport 是滚动区的可视区
    /// 窗口坐标矩形——hover 滚动补偿用它把存量光标位置换算成行流内
    /// 落点,与渲染同源,不另推布局。
    /// 最后一项说此刻在动还是停下了:滚动中先不开始做缩略图。
    ListScrolled(BrowserPaneId, f32, bennu_ui_types::Rectangle, ScrollMotion),
    /// 拖着分屏中间的线：前一个窗格要占几成（0–1），先不存。
    SplitShareDragged(f32),
    /// 拖完松开：存下来。
    SplitShareChosen(f32),
    /// 拖着分栏里第几栏右边的线（Tondo 画的窗口）：它要占一页的几成，先不存。
    ColumnShareDragged(usize, f32),
    /// 拖完松开：那一栏最后占一页的几成，存下来。
    ColumnShareChosen(usize, f32),
    OpenDirectoryFromMiddleClick(BrowserPaneId, PathBuf),
    /// 中键点击压缩包条目：直接按右键「智能解压」规则解压，替代旧的开
    /// 新标签页浏览——压缩包对中键而言是待解压的文件而不是可下钻目录。
    /// 携带 pane id 是因为智能解压守卫读 FileBrowser 级状态（回收站/包
    /// 内），该状态跟随激活 pane；update 分支先激活被点击 pane 再解压，
    /// 守卫才能按真实点击上下文判定，与右键 EntryRightClicked 同一契约。
    ArchiveMiddlePressed(BrowserPaneId, PathBuf),
    OpenTrashInNewTab(BrowserPaneId),
    /// 标签拉出了标签条，指针在主窗口里的哪；拉回去、松手了。
    TabPulled(BrowserPaneId, usize, Point),
    TabPulledBack,
    TabPullDropped,
    TabCloseRequested(BrowserPaneId, usize),
    /// 点了一个标签（Tondo 的标签条：拖着排序由它自己认，这里只是换到它）。
    TabChosen(BrowserPaneId, usize),
    /// Tondo 的标签条拖着排好了：窗格里标签（id）放到另一个标签（id）原来的位置，中间的让开。
    TabMoved(BrowserPaneId, usize, usize),
    NavigateTo(PathBuf),
    OpenPath(PathBuf),
    /// 右键「智能解压到当前文件夹」。
    SmartExtractSelected,
    /// 右键「解压到 <包名>/」：在归档旁新建包名文件夹后逐个解压。
    ExtractSelectedToArchiveFolder,
    /// 右键「解压到...」：先选文件夹。
    ExtractSelectedToChosenFolder,
    /// 「解压到...」选完文件夹（取消是 `Ok(None)`）：这几个压缩包解进去。
    ExtractionFolderChosen(Vec<PathBuf>, Result<Option<PathBuf>, String>),
    /// 右键「检查归档」。
    CheckSelectedArchives,
    /// 右键「查看归档内容」：安装包、电子书这类外壳双击交给默认程序，从这里进去看。
    BrowseArchive(PathBuf),
    TrashOpened,
    /// 地址框丢了键盘焦点：不编辑了。
    AddressInputBlurred(BrowserPaneId),
    /// 预览窗里的预览键不是在搜索条里打字：关预览。
    RenameInputChanged(String),
    /// 改名框里按了 Esc（Tondo 的输入框自己收着 Esc，交回这一条）：放弃，不提交。
    RenameCanceled,
    BeginRename(PathBuf),
    OpenTerminalHere(PathBuf),
    RenameSelected,
    CreateDirectory(PathBuf),
    CreateEmptyFile(PathBuf),
    TrashSelected,
    RestoreSelected,
    EmptyTrashRequested,
    /// 清空之前看了一眼：里面有没有东西。
    TrashCheckedForEmptying(Result<bool, String>),
    CopySelected,
    DuplicateSelected,
    NewFolderFromSelection,
    CopyPathSelected,
    CreateSymlinkSelected,
    MoveSelected,
    ClipboardBatchPrepared,
    PastePending,
    DesktopClipboardReadFinished {
        paste_target: LandingFolder,
        content: Result<Option<DesktopClipboardContent>, String>,
    },
    ClipboardFileCreated(Result<PathBuf, String>),
    DesktopActivationReceived(DesktopActivationEvent),
    DesktopActivationRuntimeFailed(String),
    FileDropOperationSelected(FileClipboardOperation),
    FileDropCancelled,
    /// 要落下的一批文件，每个去哪、撞没撞名后台算好了。
    LandingPlanned(Box<PlannedLanding>),
    /// 做出来的要选中，在列表里找好了。
    ResultsLocated(Box<LocatedResults>),
    /// 移走了焦点所在的 `gone`，焦点该让给谁。
    FocusedEntryRemoved {
        gone: PathBuf,
        next: Option<PathBuf>,
    },
    /// 对选中的一批动手要的备好了。
    OperationPlanned(Box<PlannedOperation>),
    /// 「合并」把冲突目录展开成子项传输后的回执;随后走统一的冲突复查。
    TransferConflictMergesExpanded {
        mode: TransferConflictMode,
        expansion: Result<(Vec<QueuedTransfer>, Vec<TransferConflictItem>), String>,
    },
    TransferConflictChoiceSelected(TransferConflictChoice),
    TransferConflictApplyToAllToggled,
    TransferConflictCancelRequested,
}

// bennu-preview 的面板泛型以 `Message: From<PreviewMessage>` 为边界契约
// （portal 同形实现）；预览消息只在 FileBrowser::handle_preview_message 处理。
impl From<PreviewMessage> for Message {
    fn from(message: PreviewMessage) -> Self {
        Message::Preview(message)
    }
}

// 纯搬移：SidebarLocation/SidebarLocationKind 已下沉 bennu-sidebar
// （主程序与 portal 共用）；re-export 维持 crate::model::* 既有路径。
pub(crate) use bennu_sidebar::{SidebarLocation, SidebarLocationKind};
mod browser_location;
pub(crate) use browser_location::{BrowserLocation, LocationKey};
mod history;
pub(crate) use history::HistoryEntry;
mod read_failure;
pub(crate) use read_failure::{LocationReadFailure, ReadFailureReason};
mod search_results;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavigationMode {
    RecordHistory,
    KeepHistory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathSuggestionDirection {
    Next,
    Previous,
}
