use std::collections::HashMap;
use std::path::PathBuf;

use bennu_state::StateDatabase;
use bennu_theme::scroll_report::ScrollMotion;
use bennu_theme::{AppearanceMode, ColorSchemePreset, MatugenColors, ThemeMode};
use desktop_linux::{
    DesktopActivationEvent, DesktopClipboardContent, FileClipboardOperation, StorageDeviceId,
    StorageDeviceSnapshot, TerminalChoice, WaylandDndFileDrop, WaylandFileDragIcon,
    WaylandFileDragSourceEvent, WaylandFileDropTargetEvent, WaylandFileDropTargetSessionId,
    WaylandWindowHandle,
};
use file_core::{
    DirectoryDiscoveryBatch, DirectoryEntry, DirectoryMetadataResolution, FileKind,
    TrashRestoreEntry, TrashScan,
};
use file_search::{
    SearchHit, SearchPathConfigurationStatus, SearchPathPreferences, SearchServiceStatus,
    VersionedSearchPathPreferences,
};
use iced::keyboard;
use iced::{event, mouse, window, Point};

use crate::app::archive_creation::ArchiveCreationMessage;
use crate::app::archive_extraction::ArchiveExtractionMessage;
use crate::app::archive_member_password::{
    ArchiveMemberPasswordAction, ArchiveMemberPasswordMessage,
};
use crate::app::checksum::ChecksumMessage;
use crate::app::convert::ConvertMessage;
use crate::config::{RenderingGpuPreference, UiLanguage, UiLanguageSetting, UserConfig};
use crate::network_connections::{
    NetworkConnectionMessage, SidebarNetworkConnectionContextMenuState,
};
use crate::shortcuts::{CaptureSlot, FileContentKey};
use crate::sidebar_devices::{
    SidebarDeviceAction, SidebarDeviceActionRequest, SidebarDeviceContextMenuState,
};
use crate::startup_rendering::StartupRenderingEnvironmentStatus;
use crate::thumbnail_cache::ThumbnailLoadOutcome;
use file_operations::FileOperationCompletion;
use file_operations::QueuedTransfer;

pub(crate) use crate::text_preview::TextPreviewDocument;
pub(crate) use file_core::{TransferConflictItem, TransferConflictMetadata};

mod address_bar;
pub(crate) use address_bar::{
    breadcrumb_segments, displayed_address_directory, AddressEditingSession,
    AddressEditingSessionId, AddressSuggestionRequest, BreadcrumbSegment, BreadcrumbSegmentKind,
    PaneAddressBarTransition, PaneAddressEditingSession,
};
pub(crate) use bennu_preview::formatting::invalid_entry_name_label;
mod browser_panes;
mod directory_listing;
pub(crate) use browser_panes::next_content_revision;
pub(crate) use browser_panes::{
    empty_directory_entry_snapshot, pane_entry, BrowserPane, BrowserPaneId, BrowserPaneLayout,
    BrowserTab, BrowserViewMode, ColumnBrowserViewport, DirectoryCollectionPhase,
    DirectoryEntrySnapshot, DirectoryExpansionLoadContext, DirectoryLoadFailure,
    DirectoryLoadRequest, DirectoryLoadingPlaceholder, DirectoryLoadingPlaceholderEntry,
    DirectoryMetadataLoadContext, DirectoryMetadataLoadFailure, DirectoryMetadataLoadRequest,
    DirectoryOrderPhase, EntryEdit, ExpandedDirectory, ExpandedDirectoryLoadRequest,
    ExpandedDirectoryStatus, IconGridExpansionSessionId, IconGridViewport,
    ListExpansionFollowSessionId, SelectedItem, SelectedPaths, SelectionChange,
    SelectionEditEffect, SelectionMark, SplitAxis, SplitRegion,
};
pub(crate) use directory_listing::{
    ListingResortRequest, ListingSource, PrebuiltDirectoryDiscovery, ResortReason,
};
mod path_migration;
mod tab_strip;
pub(crate) use tab_strip::TabStripScroll;
mod split_layout;
pub(crate) use split_layout::{SPLIT_DIVIDER_WIDTH, SPLIT_PORTION_TOTAL};
mod trash;
pub(crate) use trash::{TrashRefreshCompletionDecision, TrashRefreshRequest, TrashRefreshState};
mod selection;
pub(crate) use selection::{
    ColumnEntryBounds, ListSelection, SelectionMarquee, SelectionMarqueePhase,
    SelectionMarqueeScrollAnchor, SelectionMarqueeSource,
};
mod icon_grid_expansion;
#[cfg(test)]
mod icon_grid_expansion_tests;
pub(crate) use icon_grid_expansion::{
    IconGridAnchorReconciliation, IconGridChildSwitch, IconGridExpandedDirectory,
    IconGridExpansionAnchor, IconGridExpansionContext, IconGridExpansionFollowAdvance,
    IconGridExpansionMigration, IconGridExpansionState, IconGridRemovedPathReconciliation,
};
mod list_view_preferences;
pub(crate) use list_view_preferences::{
    list_column_kind_config_value, list_column_kind_from_config_value, ListColumnConfig,
    ListColumnKind, ListSortPreference, ListViewPreferences,
};
mod file_grouping;
pub(crate) use file_grouping::{
    active_file_group_index, active_file_group_span, date_group_key, dynamic_size_buckets,
    file_group_rail_visible, file_group_scroll_target_offset, file_grouping_entry_visible,
    kind_category_group_key, name_initial_group_key, size_group_bucket_index, FileGroupDescriptor,
    FileGroupKey, FileGroupRailEntry, FileGroupingMode,
};
mod list_directory_summary;
pub(crate) use list_directory_summary::{
    FolderSummaries, ListDirectorySizeDisplayMode, ListDirectorySummary, ListDirectorySummaryCache,
    ListDirectorySummaryLoadRequest, RecursiveTotalSize,
};
mod clipboard_batch;
pub(crate) use clipboard_batch::ClipboardBatch;
mod file_entry_content_modifier;
pub(crate) use file_entry_content_modifier::FileEntryContentModifier;
mod advanced_new_folder;
pub(crate) use advanced_new_folder::{
    AdvancedNewFolderMessage, AdvancedNewFolderMode, AdvancedNewFolderState, CreatedEntryAfter,
    NestedParentListing, PlannedFolder, PlannedFolderStatus,
};
mod convert;
pub(crate) use convert::{
    AudioConvertOptions, AudioEdit, ConversionSettings, ConvertDefaults, ConvertEdit,
    ConvertInputError, ConvertScene, ConvertSource, ConvertState, ConvertibleMediaKind,
    ImageConvertOptions, ImageEdit, MediaOptions, MediaSection, QualityChoice, QualityControl,
    QualitySelection, ResizeChoice, ResizeSelection, SectionEdit, SizeUnit, VideoClip,
    VideoConvertOptions, VideoEdit, VideoTarget, AUDIO_TARGET_FORMATS, CONVERT_SCENES, FPS_CHOICES,
    IMAGE_TARGET_FORMATS, QUALITY_PRESETS, RESIZE_PERCENT_CHOICES, SIZE_UNITS,
};
mod batch_rename;
pub(crate) use batch_rename::{
    same_parent, BatchRenameCaseRule, BatchRenameExtensionMode, BatchRenameInsertMode,
    BatchRenameInsertRule, BatchRenameMessage, BatchRenamePreviewRow, BatchRenamePreviewStatus,
    BatchRenameRandomMode, BatchRenameRemoveClass, BatchRenameRemoveMode, BatchRenameRemoveRule,
    BatchRenameReplaceRule, BatchRenameReplaceScope, BatchRenameRule, BatchRenameRuleKind,
    BatchRenameRuleParams, BatchRenameSequenceRule, BatchRenameSliceMode, BatchRenameSliceRule,
    BatchRenameSortMode, BatchRenameSource, BatchRenameSourceNameError, BatchRenameState,
    BatchRenameTemplateRule, BatchRenameTemplateToken,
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
    PermissionBatchOutcome, PermissionBatchPathFailure,
};
// 纯搬移：SQLite 预览模型类型已下沉 bennu-preview，此处 re-export 维持
// crate::model::SqlitePreviewMessage 等既有调用路径不变。
pub(crate) use bennu_preview::sqlite_preview::{SqlitePreviewMessage, SqlitePreviewTab};
// 纯搬移：预览聚合模型已下沉 bennu-preview，此处 re-export 维持
// crate::model::PreviewState 等既有调用路径不变。
pub(crate) use bennu_preview::preview::{
    AudioPreviewPlayback, ImagePreviewContent, PreviewContent, PreviewSize, PreviewState,
    PreviewWindowProfile, RemotePreviewCacheFinished, RemotePreviewCacheMessage,
    VideoPreviewPlayback,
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
pub(crate) use bennu_theme::window_controls::{
    WindowControlKind, WindowControlPlacement, WindowControlSide, WindowControlVisibility,
    WindowControlsConfig, WindowFrameState,
};
pub(crate) use context_menu_items::{FileAreaMenuItem, TrashMenuItem};
pub(crate) use context_menu_layout::{
    ContextMenuLayoutConfigValues, ContextMenuPreferences, ContextMenuSettingsPage,
    ContextMenuSettingsRow, FileEntryMenuEntry, SelectionMenuAvailability,
    CONTEXT_MENU_SETTINGS_PAGES,
};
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
    DirectoryFallbackOutcome, IndexedSearchOutcome, IndexedSearchRequest, InputHistory,
    LastSearchScope, SearchDateField, SearchDatePreset, SearchDirectoryScope,
    SearchEntryTypePreset, SearchFilterMenu, SearchFilterPick, SearchFilterPresetState,
    SearchHistory, SearchHistoryInteraction, SearchHitDetail, SearchInputFocus,
    SearchInputFocusCheckOrigin, SearchInputFocusCheckRequest, SearchInputStabilizationRequest,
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
pub(crate) use file_drop::{
    FileDragGestureId, FileDropLayoutRequest, FileDropLayoutState, FileDropOrigin,
    FileDropSessionIdentity, FileDropSessionPhase, FileDropSessionState, FileDropTarget,
    FrozenFileDropTarget, InternalFileDragSnapshot, TabDropDestination, TabDropHover,
    TabFileDropTarget, TabFileDropTargetBounds,
};
mod x11_dnd;
pub(crate) use x11_dnd::X11DndMessage;
mod drag;
pub(crate) use drag::{
    BlankArea, BreadcrumbDropTargetBounds, DirectoryFileDragTargetBounds,
    FileDragBlockedDirectoryBounds, FileDragDropIntent, FileDragHitTestBounds,
    FileDragNativeDndState, FileDragPhase, FileDragPreviewEntry, FileDragSpringHover,
    FileDragSpringSource, FileDragState, FileDragStationaryAction, FileDropEntryTargetBounds,
    FileDropHitTestBounds, LastPointerPress, PaneDragPointerPress, PaneDragState, PaneDropTarget,
    PressSpot, SidebarBookmarkDragState, SidebarBookmarkDropSlot, SidebarFileDragTargetBounds,
    TabDragMode, TabDragState, TabSplitTarget,
};
pub(crate) use drag::{DraggedPaths, FileDragSources};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ScrollbarRegion {
    Sidebar,
    AddressBar(BrowserPaneId),
    TabStrip(BrowserPaneId),
    PaneList(BrowserPaneId),
    PaneIcons(BrowserPaneId),
    ColumnBrowser(BrowserPaneId),
    Column {
        pane_id: BrowserPaneId,
        directory: PathBuf,
    },
    OpenWithApplications,
    ToolbarPalette,
    OperationQueue,
    BatchRenamePreview,
    SearchHistory,
    PreviewDirectory,
    PreviewArchive,
    PreviewDocument,
    TextPreview,
    MarkdownPreview,
    PreviewSqliteTables,
    PreviewSqliteData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StartupDirectoryValidationRequest {
    pub(crate) generation: u64,
    pub(crate) input: String,
    pub(crate) directory: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartupDirectoryAvailability {
    Usable,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StartupSessionSource {
    Home,
    CustomDirectory(PathBuf),
    PreviousSession,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StartupSessionPlanRequest {
    pub(crate) home: PathBuf,
    pub(crate) source: StartupSessionSource,
}

#[derive(Debug, Clone)]
pub(crate) enum StartupSessionPlan {
    Directory {
        directory: PathBuf,
        error: Option<String>,
    },
    Session(BrowserSessionSnapshot),
}

#[derive(Debug, Clone)]
pub(crate) struct ClassifiedStartupSession {
    pub(crate) request: StartupSessionPlanRequest,
    pub(crate) plan: StartupSessionPlan,
}

#[derive(Debug, Clone)]
pub(crate) struct LoadedStateDatabase {
    pub(crate) database: StateDatabase,
    pub(crate) column_width_overrides: HashMap<usize, f32>,
    /// 上次保存栏宽时的参考内容宽度;None 表示旧数据未记录过(按当前窗口兜底)。
    pub(crate) column_width_reference_content_width: Option<f32>,
    pub(crate) classified_startup_session: Option<ClassifiedStartupSession>,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    StartupEnvironmentLoaded(Box<StartupEnvironment>),
    /// 预览子系统的全部消息（命令层、订阅、状态机、面板共用的 PreviewMessage）：
    /// 宿主只有这一个入口，不再有同义的散装变体。
    Preview(PreviewMessage),
    TerminalPanel(crate::terminal_panel::TerminalPanelMessage),
    SidebarLocationsLoaded(Vec<SidebarLocation>),
    SidebarDevicesLoaded(StorageDeviceSnapshot),
    /// 设备、挂载或网络位置变了：重新加载侧栏设备和网络位置状态。
    StorageChanged,
    SidebarDeviceHovered(StorageDeviceId),
    SidebarDeviceHoverCleared(StorageDeviceId),
    SidebarDevicePressed(StorageDeviceId),
    SidebarDeviceMiddlePressed(BrowserPaneId, StorageDeviceId),
    SidebarDeviceRightClicked(StorageDeviceId),
    SidebarDeviceActionSelected(StorageDeviceId, SidebarDeviceAction),
    SidebarDeviceActionFinished(
        SidebarDeviceActionRequest,
        SidebarDeviceAction,
        Result<bennu_sidebar::SidebarDeviceActionOutcome, String>,
    ),
    EncryptedUnlock(crate::app::encrypted_unlock::EncryptedUnlockMessage),
    NetworkAddress(crate::app::network_address::NetworkAddressMessage),
    NetworkNeighborhood(crate::app::network_neighborhood::NetworkNeighborhoodMessage),
    AdminFolder(crate::app::admin_folders::AdminFolderMessage),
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
    /// 后台数好的状态栏统计（见 `count_stale_directory_totals`）。
    DirectoryTotalsCounted(BrowserPaneId, crate::directory_totals::DirectoryTotalsState),
    /// 后台按文件信息排好的列表；信息还没齐时没有（见 `resort_listing_command`）。
    ListingResorted(
        ListingResortRequest,
        Option<crate::commands::ResortedListing>,
    ),
    TrashLoaded(u64, Result<TrashScan, String>),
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
        changes: Vec<file_operations::TransferEntryChange>,
    },
    FileOperationScanned {
        task_id: u64,
        scanned_items: usize,
    },
    /// 目标盘放不下：任务停着等回答。
    FileOperationSpaceShortage {
        task_id: u64,
        shortage: file_core::SpaceShortage,
    },
    SpaceShortageAnswered(crate::app::space_shortage::SpaceShortageAnswer),
    FileOperationMovesRenamed {
        moves: Vec<file_operations::CompletedTransfer>,
    },
    FileOperationFinished(u64, FileOperationCompletion),
    OperationProgressAnimationTick,
    /// 状态库有写入（或刚开始监视）：看看别的进程是否改了设置。
    StateDatabaseChanged,
    /// 重读的设置（别的 Bennu 进程可能改过）。
    StoredUserPreferencesRead(Result<crate::config::UserPreferences, String>),
    FileDragSpringOpenTick,
    BreadcrumbDropTargetHovered(BrowserPaneId, PathBuf),
    BreadcrumbDropTargetHoverCleared(BrowserPaneId, PathBuf),
    DesktopNotificationPublished(Result<(), String>),
    FileOperationIndicatorPressed,
    /// 在弹出的任务列表外面按了（Tondo 画的窗口）：收起。按在圆钮上时圆钮自己先开关了一次，这里只收不开。
    FileOperationListDismissed,
    FileOperationPauseToggled(u64),
    FileOperationCancelRequested(u64),
    FileOperationDetailsCopyRequested(u64),
    /// 任务行上右键。
    FileOperationMenuRequested(u64),
    /// 点做完的任务行：去结果所在的地方看。
    FileOperationLandingOpened(u64),
    /// 失败的任务再试一次（只做没做成的部分）。
    FileOperationRetryRequested(u64),
    FileOperationClearRequested(u64),
    FileOperationClearFinishedRequested,
    ThumbnailLoaded(ThumbnailLoadOutcome),
    Tags(crate::app::tags::TagMessage),
    /// 刚读完的一批显示着的条目里有带标签、文件夹样式的（已写进条目里）：界面要重画。
    EntryAttributesFound,
    /// 侧栏收藏、路径栏上的文件夹读到的样式（没有样式的也在里面）。
    FolderStylesRead(Vec<(std::path::PathBuf, file_core::FolderStyle)>),
    GitStatus(crate::app::git_status::GitStatusMessage),
    IconGridDirectoryToggled(BrowserPaneId, IconGridExpansionAnchor),
    ListDirectoryToggled(BrowserPaneId, PathBuf),
    FlatEntryClicked(BrowserPaneId, PathBuf),
    /// 详细列表自己认完点、Ctrl 点、Shift 点、框选、方向键以后选中的那几项（Tondo 画的列表，项见
    /// `FileBrowser::list_items`）。
    ListSelectionChosen(BrowserPaneId, ListSelection),
    /// 图标网格认完的选中：一格一个条目，下标是窗格条目里的。
    GridSelectionChosen(BrowserPaneId, ListSelection),
    /// 点了列头（Tondo 画的列表）：按这一列排，已经按它排着就换方向。
    ListSortColumnChosen(BrowserPaneId, ListColumnKind),
    /// 拖着列头之间的缝（Tondo 画的列表）：各列要多宽，先不存。
    ListColumnsResized(Vec<(ListColumnKind, f32)>),
    /// 拖完松开：各列最后多宽，存下来。
    ListColumnsResizeChosen(Vec<(ListColumnKind, f32)>),
    /// 分栏里一栏的列表认完的选中（Tondo 画的分栏）：哪一栏（它列的是哪个文件夹），选了它里面的哪些。
    ColumnSelectionChosen(BrowserPaneId, PathBuf, ListSelection),
    /// 文件放到了这里（Tondo 画的窗口）：拖进来的 `file://` 地址原样，和是不是自己窗口里拖出来的。
    FilesDropped(FileDropTarget, Vec<String>, tondo::DragOrigin),
    /// 窗格里的文件列表拿到了键盘焦点（点进去、Tab 进来，Tondo 画的窗口）：它成了活动的窗格。
    PaneFocused(BrowserPaneId),
    /// 拖着文件在窗格里的这个文件夹上停了半秒（Tondo 画的窗口）：打开它接着往里拖。
    DragRestedOnFolder(BrowserPaneId, PathBuf),
    ListHeaderRightClicked(BrowserPaneId),
    ListColumnVisibilityToggled(ListColumnKind),
    FileGroupingModeSelected(FileGroupingMode),
    /// 分组索引栏的点击/扫动落点:按下与按住换档都发同一条消息,目标
    /// 组序在更新层换算成滚动偏移并主动回写视口状态(scroll_to 不回发
    /// on_scroll)。扫动的按住状态由索引栏组件局部持有,不进全局状态。
    FileGroupingRailTargetSelected {
        pane: BrowserPaneId,
        group_index: usize,
    },
    ListColumnResizeStarted(BrowserPaneId, ListColumnKind),
    ListColumnReorderStarted(BrowserPaneId, ListColumnKind),
    ListHeaderColumnEntered(BrowserPaneId, ListColumnKind),
    ListHeaderColumnExited(BrowserPaneId, ListColumnKind),
    ListDirectorySummaryLoaded(
        ListDirectorySummaryLoadRequest,
        Result<ListDirectorySummary, String>,
    ),
    ColumnEntryClicked(BrowserPaneId, PathBuf),
    ColumnBlankRightClicked(BrowserPaneId, PathBuf),
    EntryReleased(BrowserPaneId, PathBuf),
    EntryRightClicked(BrowserPaneId, PathBuf),
    EntryHovered(BrowserPaneId, PathBuf),
    EntryHoverCleared(BrowserPaneId, PathBuf),
    /// 分组索引栏进入/离开:栏是事件屏障,光标在栏内时下层行收不到
    /// exit、栏外滚动重算也不得命中,两个方向都要显式入账。
    FileGroupingRailCursorEntered(BrowserPaneId),
    FileGroupingRailCursorExited(BrowserPaneId),
    DropTargetHovered(BrowserPaneId, PathBuf),
    DropTargetHoverCleared(BrowserPaneId, PathBuf),
    DropTargetReleased(BrowserPaneId, PathBuf),
    BlankPressed(BrowserPaneId, BlankArea),
    BlankAreaRightClicked(BrowserPaneId, PathBuf),
    TrashBlankAreaRightClicked(BrowserPaneId),
    SidebarHovered(PathBuf),
    SidebarHoverCleared(PathBuf),
    SidebarTrashHovered,
    SidebarTrashHoverCleared,
    /// 应用内拖放时指针在侧栏上移动；位置取窗口坐标 `cursor_position`。
    SidebarPointerMoved,
    SidebarPointerExited,
    SidebarBookmarkPressed(PathBuf),
    SidebarBookmarkRightClicked(PathBuf),
    SidebarBookmarkEntered(PathBuf),
    SidebarBookmarkReleased,
    SidebarBookmarkAddRequested(PathBuf),
    SidebarBookmarkDeleteRequested(PathBuf),
    /// 侧栏里点了一个智能文件夹（它存的 `f:` 写法）。
    SmartFolderOpened(String),
    SmartFolderRightClicked(String),
    SmartFolderRemoved(String),
    SidebarResizeStarted,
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
    SplitResizeStarted,
    CursorMoved {
        window: window::Id,
        position: Point,
    },
    CursorLeft {
        window: window::Id,
    },
    ColumnBrowserCursorEntered(BrowserPaneId),
    ColumnBrowserCursorExited(BrowserPaneId),
    ColumnEntryBoundsMeasured(Vec<ColumnEntryBounds>, Vec<iced::Rectangle>),
    KeyboardContextMenuAnchorMeasured(Vec<ColumnEntryBounds>),
    BreadcrumbDropTargetBoundsMeasured(u64, Vec<BreadcrumbDropTargetBounds>),
    FileDropLayoutMeasured(FileDropLayoutRequest, FileDragHitTestBounds),
    PaneCursorEntered(BrowserPaneId),
    PaneCursorExited(BrowserPaneId),
    KeyboardModifiersChanged(keyboard::Modifiers),
    KeyboardKeyPressed {
        /// 按的是哪个键，不算 Shift 这些修饰：快捷键按它认。
        key: keyboard::Key,
        /// 这个键按出来的是什么：Shift、AltGr、键盘布局都算进去，只有 Ctrl 不算。终端按它打字。
        modified_key: keyboard::Key,
        modifiers: keyboard::Modifiers,
        status: event::Status,
    },
    FileContentKeyRouted(FileContentKey),
    /// 找到的重复文件（多出来的副本）：还在这个文件夹里就选中。
    DuplicatesFound {
        folder: PathBuf,
        copies: Vec<PathBuf>,
    },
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
    DragSelectionFinished,
    GlobalErrorNotificationElapsed(u64),
    GlobalErrorNotificationPointerEntered(u64),
    GlobalErrorNotificationPointerExited(u64),
    GlobalErrorNotificationDismissed(u64),
    DismissFloating,
    ArchiveCreation(ArchiveCreationMessage),
    Convert(ConvertMessage),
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
    FileContextMenuExpansionChanged(FileContextMenuExpansion),
    DeleteSelectedPermanently,
    ContextMenuPreviewExpansionChanged(Option<FileAreaMenuItem>),
    DestructiveActionConfirmed,
    DestructiveActionCanceled,
    AuxiliaryWindowCloseRequested(window::Id),
    AuxiliaryWindowResized(window::Id, f32, f32),
    /// 主窗口排出来的大小变了（按此刻的界面缩放）。
    MainWindowLaidOut(iced::Size),
    X11Dnd(X11DndMessage),
    WindowMinimizeRequested(window::Id),
    WindowMaximizeToggled(window::Id),
    WindowMaximizedObserved(window::Id, WindowFrameState),
    WindowDragRequested(window::Id),
    WindowResizeRequested(window::Id, window::Direction),
    WindowFocused(window::Id),
    WindowUnfocused(window::Id),
    WindowPointerPressed {
        window: window::Id,
        button: mouse::Button,
        status: event::Status,
    },
    /// 任一窗口里松开左键：结束进行中的拖拽（被控件捕获时只结束标签拖拽）。
    WindowPointerReleased(event::Status),
    AddressEditingRequested(BrowserPaneId),
    BreadcrumbSegmentPressed(BrowserPaneId, PathBuf),
    AddressDraftChanged(BrowserPaneId, String),
    AddressEditingSubmitted(BrowserPaneId),
    AddressSuggestionSelected(BrowserPaneId, PathBuf),
    AddressSuggestionInputStabilized(AddressSuggestionRequest),
    AddressSuggestionsLoaded(AddressSuggestionRequest, Vec<PathBuf>),
    AddressBarScrolled,
    SearchInputChanged(String),
    SearchInputStabilized(SearchInputStabilizationRequest),
    SearchSubmitted,
    SearchHistoryKeywordSelected(String),
    SearchHistoryKeywordRemoved(String),
    SearchHistoryCleared,
    SearchInputFocusChecked(SearchInputFocusCheckRequest, SearchInputFocus),
    SearchHistoryPopupPointerEntered,
    SearchHistoryPopupPointerExited,
    SearchFilterMenuOpened(SearchFilterMenu),
    SearchFilterMenuClosed,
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
    SearchKeywordCleared,
    SearchWorkspaceClosed,
    SearchResultsLoaded(IndexedSearchRequest, IndexedSearchOutcome),
    SearchScopeRootValidated(
        IndexedSearchRequest,
        file_search::SearchQuery,
        tokio_util::sync::CancellationToken,
        bool,
    ),
    SearchDirectoryBatchLoaded(SearchRunId, Vec<SearchHit>),
    SearchDirectoryFinished(SearchRunId, DirectoryFallbackOutcome),
    SearchOpenContainingDirectory(PathBuf),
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
    SystemModeChanged(AppearanceMode),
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
    AboutRepositoryLinkOpened(Result<(), String>),
    ContextMenuSettingsPageSelected(ContextMenuSettingsPage),
    ContextMenuSettingsItemToggled {
        page: ContextMenuSettingsPage,
        index: usize,
    },
    /// 设置里把第 `from` 行拖到了第 `to` 个位置。
    ContextMenuSettingsItemMoved {
        page: ContextMenuSettingsPage,
        from: usize,
        to: usize,
    },
    /// 设置里点了恢复默认：先开确认框。
    SettingsResetRequested(SettingsReset),
    /// 确认框里确认、取消（确认的是开着的那一个）。
    SettingsResetConfirmed,
    SettingsResetCanceled,
    ThemeModeSelected(ThemeMode),
    ColorSchemePresetSelected(ColorSchemePreset),
    WindowControlVisibilityToggled(WindowControlKind),
    /// 设置里的标题栏预览上拖完一个按钮：放到 `side`，排在 `before` 前面（`None` 排在这一边最后）。
    WindowControlPlaced {
        kind: WindowControlKind,
        side: WindowControlSide,
        before: Option<WindowControlKind>,
    },
    WindowControlsReset,
    SidebarStyleSelected(bennu_theme::window_controls::SidebarStyle),
    FileIconStyleSelected(bennu_theme::file_icons::FileIconStyle),
    ApplicationLogsRefreshRequested,
    ApplicationLogsLoaded(
        ApplicationLogRequest,
        Result<Vec<ApplicationLogEntry>, String>,
    ),
    ApplicationLogThresholdSelected(ApplicationLogLevel),
    ShowHiddenFilesToggled,
    ListDirectorySizeDisplayModeToggled,
    HandPointerOnControlsToggled,
    VisibleColumnCountSelected(usize),
    ColumnWidthAdjustModeSelected(crate::config::ColumnWidthAdjustMode),
    BlankDoubleClickSelected(crate::config::BlankDoubleClick),
    NetworkListThumbnailDownloadsToggled,
    SearchContentIndexingToggled,
    PreviewSizeLimitInputChanged(usize, String),
    PreviewSizeLimitInputCommitted(usize),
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
    ApplicationWindowCloseCommandsFinished,
    ApplicationShutdownPersisted(Result<(), String>),
    TerminalEmulatorSelected(TerminalChoice),
    TerminalShellSelected(String),
    RenderingGpuPreferenceSelected(RenderingGpuPreference),
    RestartRequested,
    RestartNoticeDismissed,
    InstalledFontsRead(std::sync::Arc<bennu_theme::font_families::InstalledFonts>),
    InstalledTerminalsRead(Vec<desktop_linux::InstalledTerminal>),
    FontSelected(crate::app::font_settings::FontRole, String),
    /// 设置里选了正文字号（像素）。
    TextSizeSelected(u16),
    /// 浏览内容区上的 Ctrl+滚轮：调密度档（普通滚轮在滚动控件里自己滚，不经过应用）。
    ViewDensityWheel(ScrollbarRegion, mouse::ScrollDelta),
    WindowChromeAnimationTick,
    ColumnBrowserScrolled(BrowserPaneId, f32, f32),
    ColumnScrolled(BrowserPaneId, PathBuf, f32, f32, ScrollMotion),
    /// 列表滚动位置(`report_scroll` 只在应用需要时报告:越过已排行的余量、
    /// 有输入、停下):offset_y 为内容偏移,viewport 是滚动区的可视区
    /// 窗口坐标矩形——hover 滚动补偿用它把存量光标位置换算成行流内
    /// 落点,与渲染同源,不另推布局。
    /// 最后一项说此刻在动还是停下了:滚动中先不开始做缩略图。
    ListScrolled(BrowserPaneId, f32, iced::Rectangle, ScrollMotion),
    /// 大图滚动位置:语义同 ListScrolled,网格无表头,flow 顶点即内容偏移。
    IconGridScrolled(BrowserPaneId, f32, iced::Rectangle, ScrollMotion),
    ColumnResizeStarted(BrowserPaneId, usize),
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
    TabPressed(BrowserPaneId, usize),
    TabCloseRequested(BrowserPaneId, usize),
    /// 点了一个标签（Tondo 的标签条：拖着排序由它自己认，这里只是换到它）。
    TabChosen(BrowserPaneId, usize),
    /// Tondo 的标签条拖着排好了：窗格里标签（id）放到另一个标签（id）原来的位置，中间的让开。
    TabMoved(BrowserPaneId, usize, usize),
    /// 指针进了标签：拖着标签时换位置，平时记下悬停（没选中的标签悬停才出 ×）。
    TabPointerEntered(BrowserPaneId, usize),
    TabPointerLeft(BrowserPaneId, usize),
    /// 在标签条上竖着滚滚轮：切到左边 / 右边的标签页（横着滑是滚动标签条）。
    TabStripWheeled(BrowserPaneId, iced::mouse::ScrollDelta),
    /// 标签条滚动区报上来的位置（标签放不下、能滚的时候）。
    TabStripScrolled(BrowserPaneId, TabStripScroll),
    TabDragFinished,
    TabFileDropEntered(FileDragGestureId, TabFileDropTarget),
    TabFileDropExited(FileDragGestureId, TabFileDropTarget),
    TabFileDropReleased(FileDragGestureId, TabFileDropTarget),
    TabFileDropHoverElapsed(TabDropHover),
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
    Back,
    Forward,
    AddressInputFocusChecked(BrowserPaneId, bool),
    RenameInputFocusChecked(bool),
    /// 预览窗里的预览键不是在搜索条里打字：关预览。
    PreviewWindowCloseKeyConfirmed,
    RenameInputChanged(String),
    RenameInputUndoRequested,
    RenameInputRedoRequested,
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
    CopySelected,
    DuplicateSelected,
    NewFolderFromSelection,
    CopyPathSelected,
    CreateSymlinkSelected,
    MoveSelected,
    PastePending,
    DesktopClipboardReadFinished {
        paste_target: LandingFolder,
        fallback_operation: Option<PendingOperation>,
        content: Result<Option<DesktopClipboardContent>, String>,
    },
    ClipboardFileCreated(Result<PathBuf, String>),
    DesktopActivationReceived(DesktopActivationEvent),
    DesktopActivationRuntimeFailed(String),
    WaylandWindowHandleLoaded(Result<Option<WaylandWindowHandle>, String>),
    WaylandFilesDropped(WaylandDndFileDrop),
    WaylandFileDropFailed(WaylandFileDropTargetSessionId, String),
    WaylandFileDragSourceEvent(WaylandFileDragSourceEvent),
    WaylandFileDropTargetEvent(WaylandFileDropTargetEvent),
    WaylandDndRuntimeFailed(String),
    /// 拖出位图的后台预渲染完成;gesture_id 用于校验结果归属,拖拽已
    /// 取消或手势更替时迟到结果直接丢弃。
    WaylandDragIconReady {
        gesture_id: FileDragGestureId,
        icon: Result<WaylandFileDragIcon, String>,
    },
    FileDropOperationSelected(FileClipboardOperation),
    FileDropCancelled,
    /// 冲突检查读不到某项源或目标的信息时 `conflicts` 是错误：无从判断就不能放行入队。
    TransferConflictsChecked {
        mode: TransferConflictMode,
        access: file_operations::TransferAccess,
        transfers: Vec<QueuedTransfer>,
        conflicts: Result<Vec<TransferConflictItem>, String>,
    },
    /// 「合并」把冲突目录展开成子项传输后的回执;随后走统一的冲突复查。
    TransferConflictMergesExpanded {
        mode: TransferConflictMode,
        expansion: Result<(Vec<QueuedTransfer>, Vec<TransferConflictItem>), String>,
    },
    TransferConflictChoiceSelected(TransferConflictChoice),
    TransferConflictApplyToAllToggled,
    TransferConflictCancelRequested,
}

/// 条目中键按压的消息路由契约：真实目录、指向目录的链接沿用「开新标签/分屏」；其余
/// 条目（入口 gate 已保证是受支持压缩包）改为直接智能解压。按 kind
/// 而非扩展名判定——.zip 后缀的真实目录必须继续按目录处理，目录语义
/// 优先于压缩包扩展名。
pub(crate) fn entry_middle_press_message(
    pane_id: BrowserPaneId,
    entry: &DirectoryEntry,
) -> Message {
    if entry.followed_kind() == FileKind::Directory {
        Message::OpenDirectoryFromMiddleClick(pane_id, entry.path().to_path_buf())
    } else {
        Message::ArchiveMiddlePressed(pane_id, entry.path().to_path_buf())
    }
}

#[cfg(test)]
mod middle_press_routing_tests;

// bennu-preview 的面板泛型以 `Message: From<PreviewMessage>` 为边界契约
// （portal 同形实现）；预览消息只在 FileBrowser::handle_preview_message 处理。
impl From<PreviewMessage> for Message {
    fn from(message: PreviewMessage) -> Self {
        Message::Preview(message)
    }
}

#[derive(Debug, Clone)]
pub(crate) enum PendingOperation {
    Copy(TransferSources),
    Move(TransferSources),
}

/// 一批要复制、移动的源，和从哪儿读：以管理员身份看着的文件夹里的要经 admin 后端读。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TransferSources {
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) access: desktop_linux::FileAccess,
}

/// 复制、移动、粘贴落到哪个文件夹，以什么身份往里写。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LandingFolder {
    pub(crate) directory: PathBuf,
    pub(crate) access: desktop_linux::FileAccess,
}

impl LandingFolder {
    pub(crate) fn own(directory: PathBuf) -> Self {
        Self {
            directory,
            access: desktop_linux::FileAccess::Own,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileDropPrompt {
    pub(crate) paste_directory: PathBuf,
    /// 以什么身份往里放：拖到以管理员身份看着的文件夹里的以管理员身份。
    pub(crate) access: desktop_linux::FileAccess,
    pub(crate) paths: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub(crate) enum DestructiveActionConfirmation {
    DeleteTrashEntries {
        entries: Vec<TrashRestoreEntry>,
    },
    DeletePermanently {
        paths: Vec<PathBuf>,
    },
    /// 以管理员身份看着的文件夹里删：没有回收站，直接删掉。
    DeleteAsAdministrator {
        paths: Vec<PathBuf>,
    },
    DeleteUntrashable {
        paths: Vec<PathBuf>,
    },
    EmptyTrash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferConflictMode {
    Copy,
    Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferConflictChoice {
    Replace,
    Skip,
    /// 保留两者:目标不变,策略设为 KeepBoth,由复制/移动引擎在提交时续编号为「名字 2」。
    KeepBoth,
    /// 合并:仅源与目标都是目录时提供,展开成子项传输后再逐项走冲突流程。
    Merge,
}

#[derive(Debug, Clone)]
pub(crate) struct TransferConflictState {
    pub(crate) mode: TransferConflictMode,
    /// 两头以什么身份读写：有一头是管理员时冲突按 GVfs 查、「合并」由执行时做（不先展开）。
    pub(crate) access: file_operations::TransferAccess,
    pub(crate) transfers: Vec<QueuedTransfer>,
    pub(crate) conflicts: Vec<TransferConflictItem>,
    pub(crate) current_index: usize,
    pub(crate) apply_to_all: bool,
}

impl TransferConflictState {
    pub(crate) fn current_conflict(&self) -> Option<&TransferConflictItem> {
        self.conflicts.get(self.current_index)
    }

    /// 还没答的冲突（当前这个起）：前面的已经按回答标在传输上，不能再问、再合并。
    pub(crate) fn pending_conflicts(&self) -> &[TransferConflictItem] {
        self.conflicts.get(self.current_index..).unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StartupEnvironment {
    pub(crate) home: PathBuf,
    pub(crate) system_language: UiLanguage,
    pub(crate) user_config: UserConfig,
    /// 读设置、配置时要告诉用户的事；界面接收后提示一次并据此决定能否写回。
    pub(crate) settings_recoveries: Vec<crate::config::SettingsRecovery>,
    pub(crate) state_database_path: PathBuf,
    pub(crate) rendering_environment_status: StartupRenderingEnvironmentStatus,
}

#[derive(Debug, Clone)]
pub(crate) enum ContextMenuState {
    FileArea(FileContextMenuState),
    Trash(TrashContextMenuState),
    ListColumns(ListColumnMenuState),
    SidebarBookmark(SidebarBookmarkContextMenuState),
    SidebarDevice(SidebarDeviceContextMenuState),
    NetworkConnection(SidebarNetworkConnectionContextMenuState),
    UnsavedNetworkLocation(UnsavedNetworkLocationMenuState),
    SmartFolder(SmartFolderContextMenuState),
    RightDock(RightDockMenuState),
    Terminal(TerminalMenuState),
    FileOperation(FileOperationMenuState),
    ToolbarOverflow(ToolbarOverflowMenuState),
    Toolbar(ToolbarMenuState),
}

/// 右键工具栏：只有「自定义工具栏…」。不在编辑时不给移除，免得误删（用户 2026-12-07）。
#[derive(Debug, Clone)]
pub(crate) struct ToolbarMenuState {
    pub(crate) position: Point,
}

/// 工具栏「»」打开的菜单：这条栏那一刻收起的项。窗口一变大小就关（收起的项跟着变了）。
#[derive(Debug, Clone)]
pub(crate) struct ToolbarOverflowMenuState {
    pub(crate) bar: crate::toolbar::ToolbarBar,
    /// 布局里的下标。
    pub(crate) items: Vec<usize>,
    /// 「»」按钮在窗口里的位置：顶部的菜单在它下面展开，底部的在它上面。
    pub(crate) anchor: iced::Rectangle,
}

/// 「»」和它的菜单之间的空。
const TOOLBAR_OVERFLOW_MENU_GAP: f32 = 4.0;

impl ToolbarOverflowMenuState {
    fn placement(&self) -> crate::floating_surface::FloatingPlacement {
        use crate::floating_surface::FloatingPlacement;
        match self.bar {
            crate::toolbar::ToolbarBar::Top => FloatingPlacement::At(Point::new(
                self.anchor.x,
                self.anchor.y + self.anchor.height + TOOLBAR_OVERFLOW_MENU_GAP,
            )),
            // 底部条下面没地方了：右下角贴着「»」右上方往上长。
            crate::toolbar::ToolbarBar::Bottom => FloatingPlacement::AnchorBottomRight {
                anchor: Point::new(
                    self.anchor.x + self.anchor.width,
                    self.anchor.y - TOOLBAR_OVERFLOW_MENU_GAP,
                ),
            },
        }
    }
}

/// 任务行的右键菜单。`opens_landing`、`retries` 是打开菜单那一刻这个任务能不能去看结果、能不能重试。
#[derive(Debug, Clone)]
pub(crate) struct FileOperationMenuState {
    pub(crate) position: Point,
    pub(crate) task_id: u64,
    pub(crate) opens_landing: bool,
    pub(crate) retries: bool,
}

/// 终端网格里右键（程序没要鼠标时）：复制、粘贴、全选、清屏、新标签。
#[derive(Debug, Clone)]
pub(crate) struct TerminalMenuState {
    pub(crate) position: Point,
    /// 打开菜单那一刻有没有选区（没有时「复制」点不了）。
    pub(crate) has_selection: bool,
}

/// 右键停靠区（标题栏、标签条、面板里没有自己右键菜单的地方）弹出的菜单：开关各面板、锁定。
#[derive(Debug, Clone)]
pub(crate) struct RightDockMenuState {
    pub(crate) position: Point,
    /// 打开菜单那一刻在栏里的面板和锁定状态（菜单点一下就关，不会过时）。
    pub(crate) open_panels: Vec<crate::right_dock::DockPanel>,
    pub(crate) locked: bool,
    /// 「显示鼠标悬停的项目」现在开没开。
    pub(crate) shows_hovered_item: bool,
    /// 从某个面板里右键时下面多出的那一段。
    pub(crate) panel_section: Option<DockMenuPanelSection>,
}

/// 停靠区菜单里属于某个面板的那一段，带着打开菜单那一刻的设置。
#[derive(Debug, Clone)]
pub(crate) enum DockMenuPanelSection {
    /// 信息面板：显示哪些信息。
    InfoFields(crate::info_panel::InfoPanelPreferences),
    /// 文件夹树：只限主目录（当前目录在主目录外时照样从 `/` 开始）。
    FolderTree { limit_to_home: bool },
}

impl ContextMenuState {
    /// 菜单放在哪：右键菜单钉在按下的地方，工具栏「»」的菜单贴着「»」往栏外展开。
    pub(crate) fn placement(&self) -> crate::floating_surface::FloatingPlacement {
        use crate::floating_surface::FloatingPlacement;
        let position = match self {
            Self::FileArea(menu) => menu.position,
            Self::Trash(menu) => menu.position,
            Self::ListColumns(menu) => menu.position,
            Self::SidebarBookmark(menu) => menu.position,
            Self::SidebarDevice(menu) => menu.position,
            Self::NetworkConnection(menu) => menu.position,
            Self::UnsavedNetworkLocation(menu) => menu.position,
            Self::SmartFolder(menu) => menu.position,
            Self::RightDock(menu) => menu.position,
            Self::Terminal(menu) => menu.position,
            Self::FileOperation(menu) => menu.position,
            Self::Toolbar(menu) => menu.position,
            Self::ToolbarOverflow(menu) => return menu.placement(),
        };
        FloatingPlacement::At(position)
    }

    pub(crate) fn paste_directory(&self) -> Option<&PathBuf> {
        match self {
            Self::FileArea(menu) => Some(&menu.paste_directory),
            Self::Trash(_) => None,
            Self::ListColumns(_) => None,
            Self::SidebarBookmark(_) => None,
            Self::SidebarDevice(_) => None,
            Self::NetworkConnection(_) | Self::UnsavedNetworkLocation(_) => None,
            Self::SmartFolder(_)
            | Self::RightDock(_)
            | Self::Terminal(_)
            | Self::FileOperation(_)
            | Self::Toolbar(_)
            | Self::ToolbarOverflow(_) => None,
        }
    }
}

/// 回收站里的右键菜单。回收站不是目录，没有粘贴、新建的落点，只有恢复、彻底删除、
/// 清空和属性。
#[derive(Debug, Clone)]
pub(crate) struct TrashContextMenuState {
    pub(crate) target: Option<PathBuf>,
    pub(crate) position: Point,
}

#[derive(Debug, Clone)]
pub(crate) struct ListColumnMenuState {
    pub(crate) position: Point,
    /// 菜单里列出的列：用户配置的列项里、在打开菜单的位置上有内容的那些。
    pub(crate) columns: Vec<ListColumnKind>,
}

/// 文件区菜单在哪儿打开：文件夹里能粘贴、新建；搜索结果里没有落点，多一项「打开所在
/// 文件夹」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileMenuPlace {
    Folder,
    SearchResults,
    /// 以管理员身份看着的文件夹。
    Administrator,
}

/// 菜单打在什么上：「计算校验」只给文件，「加入收藏夹」只给还没收藏的文件夹。
/// 空白处菜单没有目标，按文件记（只有条目菜单看它）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileMenuTargetKind {
    File,
    Folder,
    FavoriteFolder,
}

impl FileMenuTargetKind {
    pub(crate) fn is_directory(self) -> bool {
        self != Self::File
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FileContextMenuState {
    pub(crate) place: FileMenuPlace,
    pub(crate) target: Option<PathBuf>,
    pub(crate) target_kind: FileMenuTargetKind,
    pub(crate) paste_directory: PathBuf,
    pub(crate) selection: SelectionMenuAvailability,
    pub(crate) delete_action: FileDeleteAction,
    pub(crate) position: Point,
    pub(crate) expansion: FileContextMenuExpansion,
    /// 打开菜单时按 pane 视图模式求值的分组方式入口门控
    /// （仅空白菜单为真）；渲染层只读该结果，不再感知视图模式。
    pub(crate) grouping_entry_visible: bool,
    /// 打开菜单那一刻选中集合里的压缩包条目（真实目录内），解压两项的数据源。
    pub(crate) selection_archives: Vec<PathBuf>,
    /// 菜单发起位置在压缩包内部（含包根）：条目菜单切换为只读子集。
    pub(crate) inside_archive: bool,
    /// 键盘在菜单里停在哪；鼠标移进菜单行就清掉，两种高亮不同时出现。
    pub(crate) keyboard_highlight: Option<MenuHighlight>,
    /// 打开菜单那一刻适用于这一批的自定义动作和服务菜单。
    pub(crate) actions: crate::actions::ApplicableActions,
    /// 「标签」子菜单要的：这一批是哪些、各有什么标签、已知标签和颜色。
    pub(crate) tags: crate::app::tags::MenuTags,
}

/// 键盘在菜单里的位置：第几行，展开了子菜单时还有子菜单里的第几项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MenuHighlight {
    pub(crate) row: usize,
    pub(crate) member: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileDeleteAction {
    MoveToTrash,
    DeletePermanently,
    MixedSelection,
}

impl FileDeleteAction {
    pub(crate) fn label(self) -> String {
        match self {
            Self::MoveToTrash => tr!("Move to Trash"),
            Self::DeletePermanently => tr!("Delete Permanently"),
            Self::MixedSelection => tr!("Delete"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileContextMenuExpansion {
    None,
    /// 展开锚点组的子菜单;锚点是组内一级行对应的菜单项。
    Group(FileAreaMenuItem),
    /// 空白菜单末尾固定的「分组方式」子菜单;不进可配置菜单体系,
    /// 与组锚点共用悬停展开状态。
    FileGrouping,
    /// 服务菜单自己的子菜单（`X-KDE-Submenu`），序号是它在菜单里的第几个。
    ServiceSubmenu(usize),
    /// 「标签」子菜单：列出标签，勾上的是选中的都有的。
    Tags,
}

#[derive(Debug, Clone)]
pub(crate) struct SidebarBookmarkContextMenuState {
    pub(crate) path: PathBuf,
    pub(crate) position: Point,
}

/// 侧栏智能文件夹的右键菜单：只有移除。
#[derive(Debug, Clone)]
pub(crate) struct UnsavedNetworkLocationMenuState {
    pub(crate) mounted: desktop_linux::MountedNetworkLocation,
    pub(crate) position: Point,
}

#[derive(Debug, Clone)]
pub(crate) struct SmartFolderContextMenuState {
    pub(crate) query: String,
    pub(crate) position: Point,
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
