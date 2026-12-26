pub(crate) mod actions;
pub(crate) mod admin_folders;
mod advanced_new_folder;
mod application_logs;
mod application_shutdown;
pub(crate) mod archive_creation;
pub(crate) mod archive_extraction;
pub(crate) mod archive_member_password;
#[cfg(test)]
mod archive_member_password_tests;
pub(crate) mod archive_password;
pub(crate) mod asks;
mod batch_rename;
pub(crate) mod checksum;
mod column_resize;
mod config_persistence;
mod context_menu_settings;
pub(crate) mod convert;
mod desktop_activation;
mod directory_expansion_loading;
mod directory_metadata_demand;
mod directory_metadata_in_flight;
mod directory_recovery;
mod displayed_directory_totals;
pub(crate) mod dock_hover;
mod dropped_content;
mod duplicate_selection;
pub(crate) mod encrypted_unlock;
mod entry_attributes;
mod entry_changes;
mod entry_marks;
mod file_operation_notifications;
mod file_operation_rows;
mod file_operations;
pub(crate) mod finished_operation;
mod folder_sorting;
#[cfg(test)]
mod folder_sorting_tests;
mod folder_styles;
pub(crate) mod folder_tree;
pub(crate) mod font_settings;
pub(crate) mod gallery;
mod gallery_neighbours;
pub(crate) mod git_status;
mod global_error;
pub(crate) mod info_panel;
pub(crate) mod info_panel_rows;
pub(crate) mod launcher_editing;
mod list_choices;
mod list_directory_summaries;
#[cfg(test)]
mod list_row_cache_tests;
#[cfg(test)]
mod list_size_sorting_tests;
mod list_view_settings;
pub(crate) mod listing_order;
mod listing_resort;
pub(crate) mod main_window_preview;
mod menu_target;
mod modal;
mod navigation;
pub(crate) mod network_address;
mod network_connections;
pub(crate) mod network_neighborhood;
mod network_settings;
pub(crate) mod open_with;
#[cfg(test)]
mod pane_lifecycle_tests;
mod pane_reload;
pub(crate) mod panes;
mod path_suggestions;
mod persistence_feedback;
pub(crate) mod placed_items;
mod pointer_interactions;
mod preferences_sync;
mod preview_settings;
pub(crate) mod preview_state;
#[cfg(test)]
mod preview_window_view;
mod properties;
pub(crate) mod quick_actions_panel;
mod remote_mounts;
mod rendering_settings;
mod revealed_path;
#[cfg(test)]
mod revealed_path_tests;
pub(crate) mod right_dock;
mod root_group_keys;
mod runtime;
#[cfg(test)]
mod scaling_tests;
mod search;
mod search_index_switch;
mod search_location;
mod search_paths;
mod selection;
pub(crate) use selection::{ComputedTraits, PlannedLanding};
mod session_persistence;
mod session_restore;
pub(crate) mod shelf;
mod shortcut_commands;
mod shortcut_help;
mod shortcuts;
pub(crate) mod side_comparison;
mod sidebar_bookmarks;
mod sidebar_devices;
mod sidebar_resize;
pub(crate) mod slow_ui_trace;
pub(crate) use modal::Modal;
mod sidebar_order;
mod smart_extract;
mod smart_folders;
pub(crate) mod smooth_scroll;
pub(crate) mod space_shortage;
mod split_commands;
mod split_resize;
mod startup;
mod startup_settings;
mod super_box;
mod super_box_complete;
#[cfg(test)]
mod super_box_extras_tests;
mod super_box_find;
mod super_box_pipe;
mod super_box_shell;
mod tabs;
pub(crate) mod tags;
#[cfg(test)]
mod task_driving_tests;
mod task_end;
#[cfg(test)]
mod terminal_follow_tests;
#[cfg(test)]
mod terminal_keys_tests;
mod thumbnailing;
pub(crate) mod toolbar;
pub(crate) mod toolbar_editing;
pub(crate) mod toolbar_file_drop;
pub(crate) mod toolbar_icons;
pub(crate) mod toolbar_palette;
pub(crate) mod transfer;
pub(crate) mod transfer_service;
mod trash;
#[cfg(test)]
mod trash_tests;
mod troubleshooting_info;
mod update;
mod video_fullscreen;
mod view_modes;
mod vim_keys;
mod window_control_settings;
mod windows;

pub(crate) use properties::folder_style_error_text;
pub(crate) use runtime::run;
pub(crate) use sidebar_order::SidebarArrangement;
pub(crate) use super_box::SuperBoxMessage;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::subscription::Subscription;
use crate::task::Task;
use bennu_ui_types::keyboard;
use bennu_ui_types::window;
use bennu_ui_types::Point;
use desktop_linux::{DesktopActivationEvent, DesktopActivationRuntime, TerminalChoice};
use file_core::ScanOptions;

// 媒体预览流式订阅（自本 crate 订阅桥下沉 bennu-preview 后直连）：
// 输出 PreviewMessage，经 Message::Preview 包装回流引擎。
use bennu_preview::animated_image_preview::animated_image_preview_subscription;
use bennu_preview::engine::{audio_preview_tick_subscription, video_preview_tick_subscription};
use bennu_preview::video_preview::video_preview_subscription;

use bennu_theme::{AppearanceMode, ApplicationTheme};

use crate::app::application_shutdown::ApplicationShutdownPhase;
use crate::app::archive_creation::ArchiveCreationState;
use crate::app::archive_extraction::ArchiveExtractionState;
use crate::app::checksum::ChecksumState;
use crate::app::runtime::{
    desktop_activation_subscription, directory_watch_subscription, known_tags_subscription,
    matugen_colors_subscription, properties_watch_subscription, state_database_subscription,
    storage_change_subscription, system_mode_subscription,
};
use crate::app::windows::{
    default_preview_size, MAIN_WINDOW_INITIAL_HEIGHT, MAIN_WINDOW_INITIAL_WIDTH,
};
use crate::command_line::ApplicationLaunchRequest;
use crate::commands::startup_environment_command;
use crate::config;
use crate::config::UiLanguage;
use crate::model::ConvertState;
use crate::model::{
    AdvancedNewFolderState, ApplicationLogViewState, BatchRenameState, BrowserPane, BrowserPaneId,
    BrowserPaneLayout, BrowserTab, ClipboardBatch, ContextMenuSettingsPage, CreatedEntryAfter,
    DestructiveActionConfirmation, DirectoryOrderPhase, FileAreaMenuItem, FileDropPrompt,
    FilePropertiesState, Message, PaneAddressEditingSession, PreviewWindowProfile, PulledTab,
    SearchServiceState, SettingsCategory, SettingsSubpage, SidebarLocation,
    StartupDirectoryValidationRequest, TransferConflictState, TrashRefreshState,
};
use crate::network_connections::{NetworkConnectionEditorState, NetworkConnectionState};
use crate::open_with::OpenWithState;
use crate::operation_history::FileOperationHistory;
use crate::shortcuts::ShortcutCaptureState;
use crate::sidebar_devices::SidebarDeviceState;
use crate::startup_rendering::StartupRenderingEnvironment;
use crate::startup_trace;
use crate::thumbnail_cache::ThumbnailCache;
use ::file_operations::FileOperationQueue;
const POINTER_DRAG_ACTIVATION_DISTANCE: f32 = 3.0;
const SEARCH_SERVICE_STATUS_REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const APPLICATION_LOG_REFRESH_INTERVAL: Duration = Duration::from_secs(5);

pub(crate) struct FileBrowser {
    pub(crate) home_dir: PathBuf,
    pub(crate) trash_refresh: TrashRefreshState,
    /// 回收站批量任务运行期间,watcher 触发的回收站重扫被挂起,只置此标记;
    /// 批量任务终结时统一补刷一次,避免逐条全量重扫的平方级风暴。
    trash_batch_rescan_pending: bool,
    pub(crate) hovered_entry: Option<PathBuf>,
    cursor_paste_directory: Option<PathBuf>,
    /// 预览状态机聚合体（bennu-preview）：预览会话、窗口与媒体播放状态都在
    /// 引擎里，宿主一律经本字段显式访问。右侧停靠区的预览面板与 Space 预览共用它；
    /// 停靠区本身是后面的 `right_dock`。
    pub(crate) preview_engine: bennu_preview::engine::PreviewEngine,
    next_directory_metadata_request_generation: u64,
    directory_metadata_in_flight: directory_metadata_in_flight::DirectoryMetadataInFlight,
    /// 要给哪些显示着的条目读标签、哪些在读。
    entry_attribute_reads: entry_attributes::EntryAttributeReads,
    /// 侧栏收藏、路径栏上的文件夹样式（它们不是目录条目）。
    pub(crate) folder_styles: folder_styles::FolderStyles,
    /// 显示着的目录在 git 仓库里时各条目的状态。
    git_status: git_status::GitStatusState,
    /// 补文件信息的结果每到一次加一。信息是后台写进条目里的一次性格子，条目快照不变，
    /// 按大小、日期分组的列表行流靠它知道要重排。
    pub(crate) entry_metadata_revision: u64,
    main_window: window::Id,
    file_manager_activation: Option<Arc<DesktopActivationRuntime>>,
    focused_window: window::Id,
    system_focused_window: Option<window::Id>,
    /// 拿着系统焦点的设置、属性、LocalSend 这些窗口（另一个界面线程，没有主窗口那种编号）。
    focused_side_window: Option<crate::tondo_windows::SideWindow>,
    pub(crate) thumbnail_cache: ThumbnailCache,
    /// 各窗格的图标网格看得见哪几项（网格报的），和报的时候在哪个位置。
    grid_shown: HashMap<BrowserPaneId, (crate::model::LocationKey, Vec<std::ops::Range<usize>>)>,
    pub(crate) open_with: Option<OpenWithState>,
    /// 拖到「打开」上的文件会开出很多窗口：等人确认再开。
    pub(crate) many_openings: Option<desktop_linux::DefaultOpenings>,
    /// 超级输入框（Alt+Space）。可关闭的阻断浮层，同 `open_with`。
    pub(crate) super_box: Option<crate::super_box::SuperBox>,
    /// 框发出的命令和它们最后一次的结果；不跟着框关掉。
    pub(crate) super_box_commands: super_box_shell::SuperBoxCommands,
    pub(crate) file_drop_prompt: Option<FileDropPrompt>,
    pub(crate) admin_open_prompt: Option<admin_folders::AdminOpenPrompt>,
    pub(crate) archive_creation: Option<ArchiveCreationState>,
    pub(crate) convert: Option<ConvertState>,
    pub(crate) launcher_editing: Option<launcher_editing::LauncherEditing>,
    pub(crate) checksum: Option<ChecksumState>,
    pub(crate) archive_extraction: Option<ArchiveExtractionState>,
    pub(crate) archive_member_password: Option<archive_member_password::ArchiveMemberPasswordState>,
    /// 解锁加密分区的框。
    pub(crate) encrypted_unlock: Option<bennu_sidebar::EncryptedUnlock>,
    /// 目标盘放不下、等用户回答的任务，按问的先后；一次只显示最前面那个。任务同时跑，
    /// 两个可能一起问，后问的不能把先问的盖掉（先问的那个会一直停着）。
    pub(crate) space_shortage: std::collections::VecDeque<space_shortage::SpaceShortagePrompt>,
    /// 正在连的网络地址（地址栏里打的、局域网里点的）：连接中、要登录、问问题。
    pub(crate) network_address: Option<network_address::NetworkAddressOpen>,
    pub(crate) network_address_attempts: u64,
    /// 局域网里各处列出来的电脑、共享（几个标签看同一处时共用）。
    pub(crate) network_neighborhoods: network_neighborhood::NetworkNeighborhoods,
    pub(crate) batch_rename: Option<BatchRenameState>,
    pub(crate) advanced_new_folder: Option<AdvancedNewFolderState>,
    /// 编辑标签对话框。
    pub(crate) tag_editor: Option<tags::TagEditorState>,
    /// 搜索服务推来的已知标签（索引里出现过的），按名字排好；服务没运行时是空的。
    pub(crate) known_tags: Vec<file_core::Tag>,
    /// 侧栏「标签」那排颜色收着还是展开、挑了哪个颜色，树里展开了哪些。不存：下次打开照旧。
    pub(crate) sidebar_tags: tags::SidebarTags,
    /// 改标签按做的顺序一批一批写。
    /// 最近打开的那个右键菜单里「标签」要的：选中的是哪些、各有什么标签。
    menu_tags: tags::MenuTags,
    pub(crate) incoming_orders: crate::transfer_placeholders::IncomingOrders,
    tag_writes: tags::TagWrites,
    /// 确认时选定的收尾动作(创建后进入/新标签进入),完成边界消费一次。
    pending_created_entry_after: Option<CreatedEntryAfter>,
    pub(crate) sidebar_locations: Vec<SidebarLocation>,
    pub(crate) shelf: shelf::Shelf,
    /// 最近一次从自己窗口里拖出来的；放回自己窗口里时取走。
    own_drag: Option<selection::OwnDrag>,
    pub(crate) sidebar_devices: SidebarDeviceState,
    pub(crate) network_connections: NetworkConnectionState,
    pub(crate) network_connection_editor: Option<NetworkConnectionEditorState>,
    /// 侧栏显示时的宽度（用户拖出来的，存盘的也是它）。布局和命中区域一律用
    /// `sidebar_layout_width()`：侧栏隐藏时那里是 0。
    pub(crate) sidebar_width_when_shown: f32,
    /// 本窗口在用的右侧停靠区（`user_config.right_dock` 是存盘的那份）。
    pub(crate) right_dock: crate::right_dock::RightDock,
    gallery_pictures: gallery::GalleryPictures,
    gallery_neighbours: gallery_neighbours::GalleryNeighbours,
    /// 外壳排版时量到的主窗口里的预览多大、在哪儿量的（准的）；那里还没量到时照窗口宽和停靠区估。
    measured_main_window_preview: Option<(
        main_window_preview::PreviewSpot,
        bennu_preview::preview::PreviewSize,
    )>,
    pub(crate) info_panel: info_panel::InfoPanelState,
    menu_target: Option<menu_target::ChoiceBeforeMenu>,
    dock_hover: dock_hover::DockHoverState,
    pub(crate) quick_actions: quick_actions_panel::QuickActionsPanel,
    selection_traits: selection::SelectionTraitsCache,
    /// 文件夹树面板显示着时才有。
    pub(crate) folder_tree: Option<crate::folder_tree::FolderTree>,
    pub(crate) renaming: Option<PathBuf>,
    pending_created_entry_rename: Option<PathBuf>,
    pub(crate) clipboard_batch: Option<ClipboardBatch>,
    pub(crate) transfer_conflict: Option<TransferConflictState>,
    pub(crate) destructive_action_confirmation: Option<DestructiveActionConfirmation>,
    /// 设置窗口开着时它开在哪、多大（窗口本身在 `tondo_windows` 上）。
    pub(crate) settings_window: Option<crate::tondo_windows::SettingsWindow>,
    /// 用 Tondo 画的窗口（设置……）的界面线程：开着这样的窗口才有，一个都不开了就丢掉、线程退出。
    tondo_windows: Option<crate::tondo_windows::TondoWindows>,
    /// 界面线程起过几次：每次一份新的消息通道，订阅按它认。
    tondo_windows_generation: u64,
    /// 主窗口导出给界面线程的句柄（Wayland 的 xdg-foreign、X11 的窗口号）：设置这些窗口挂在它下面。
    pub(crate) main_window_export: Option<tondo::Parent>,
    pub(crate) properties: Option<FilePropertiesState>,
    properties_load_generation: u64,
    /// LocalSend 收发任务（进任务面板）；设备行显示每台设备最新的那次发送。
    pub(crate) transfer_tasks: transfer::TransferTasks,
    /// 两个传输窗口各自勾选的设备；关哪个窗口清哪份。
    pub(crate) checked_devices: transfer::CheckedDevices,
    /// 开着的 LocalSend 窗口里的待发列表、文字、"按 IP 添加"表单；没开是 None。
    pub(crate) local_send: Option<transfer::LocalSendWindow>,
    /// LocalSend 窗口停在"设备"还是"记录"标签（关窗不重置：下次打开还在原来那页）。
    pub(crate) local_send_page: transfer::LocalSendPage,
    /// LocalSend 传输记录（新的在前，启动时从状态库读入）。
    pub(crate) transfer_history: transfer::TransferHistory,
    /// 通过链接接收（本机卡片里的二维码）。
    pub(crate) link_receiving: transfer::LinkReceiving,
    /// 设置页收藏设备改名的输入（证书指纹 → 正在输入的名字），回车提交后清掉。
    pub(crate) favorite_alias_inputs: HashMap<String, String>,
    /// 常驻 LocalSend 服务运行时；None = 未启动或启动失败。
    pub(crate) transfer_runtime: Option<transfer::LocalSendRuntime>,
    local_send_inbox: transfer_service::LocalSendInbox,
    /// 这个进程负不负责 LocalSend 接收（同一用户只有一个 Bennu 进程收）。
    pub(crate) transfer_receiver_role: transfer::ReceiverRole,
    /// 二维码下载会话；与 transfer_window 同生命周期。
    pub(crate) transfer_session: Option<transfer::TransferSessionState>,
    /// 收到的文字，排队一次弹一条（队首在显示）。
    pub(crate) incoming_messages: std::collections::VecDeque<transfer::IncomingMessage>,
    /// 接收确认 Modal 状态（不是收藏的设备发来文件）。
    pub(crate) incoming_transfers:
        std::collections::VecDeque<transfer::IncomingTransferConfirmation>,
    /// 正在发给它的设备里，展开着对照的那一台（证书指纹）。
    pub(crate) send_verification_shown: Option<String>,
    /// 对照时看图标还是看字。
    pub(crate) verification_look: transfer::VerificationLook,
    /// 设置页设备名输入缓冲。
    pub(crate) transfer_device_alias_input: String,
    /// 设置页端口输入缓冲；启动时与已保存端口同步。
    pub(crate) transfer_port_input: String,
    /// 上一次提交的端口不合法（配置未改）。
    pub(crate) transfer_port_invalid: bool,
    /// 设置页接收目录输入缓冲；空 = 用默认的 ~/Downloads。
    pub(crate) transfer_download_dir_input: String,
    /// 上一次提交的接收目录不是绝对路径（配置未改）。
    pub(crate) transfer_download_dir_invalid: bool,
    /// 设置页 PIN 输入；None = "接收需要 PIN"关着（此时配置里也没有 PIN），启动时与已存 PIN 同步。
    pub(crate) transfer_pin_input: Option<String>,
    /// 上一次保存的 PIN 是空的（配置未改）。
    pub(crate) transfer_pin_invalid: bool,
    /// 全部窗格；浏览状态只存在这里（窗格→标签），活动窗格由 `pane_layout`
    /// 指向，没有第二份工作副本。
    pub(crate) panes: Vec<BrowserPane>,
    pub(crate) pane_layout: BrowserPaneLayout,
    pulled_tab: Option<PulledTab>,
    /// 显示和排序的规则；里面的排序是默认排序，单独选过的在 `folder_sorts`。
    pub(crate) options: ScanOptions,
    pub(crate) folder_sorts: crate::model::FolderSorts,
    application_launch_request: ApplicationLaunchRequest,
    startup_location: startup::StartupLocation,
    user_config: config::UserConfig,
    pub(crate) preview_size_limit_inputs: [String; config::PreviewSizeLimitKind::ALL.len()],
    pub(crate) preview_size_limit_errors: [Option<String>; config::PreviewSizeLimitKind::ALL.len()],
    pub(crate) preview_extension_inputs: [String; 7],
    pub(crate) preview_extension_input_errors: [Option<String>; 7],
    pub(crate) preview_extension_expanded: [bool; 7],
    pub(crate) preview_directory_expand_levels_input: String,
    pub(crate) preview_directory_expand_levels_error: Option<String>,
    pub(crate) startup_custom_directory_input: String,
    pub(crate) startup_custom_directory_error: Option<String>,
    pending_startup_directory_validation: Option<StartupDirectoryValidationRequest>,
    startup_directory_validation_generation: u64,
    pub(crate) rendering_gpu_preference: config::RenderingGpuPreference,
    /// 改了要重启才生效的设置（渲染显卡、字体）之后的提示。
    pub(crate) restart_notice_visible: bool,
    /// 「关于」里的诊断信息复制过了：那一行改为提示已复制，离开「关于」时清掉。
    pub(crate) troubleshooting_info_copied: bool,
    pub(crate) installed_fonts: font_settings::InstalledFontList,
    /// 设置常规页每次显示时重读，装了新终端不用重启。
    pub(crate) installed_terminals: Vec<desktop_linux::InstalledTerminal>,
    startup_rendering_environment: StartupRenderingEnvironment,
    pub(super) pending_renderer_restart_environment:
        Option<crate::startup_rendering::StartupRenderingEnvironment>,
    pub(crate) address_editing: Option<PaneAddressEditingSession>,
    next_address_editing_session_id: u64,
    pub(crate) column_width_overrides: HashMap<usize, f32>,
    /// 所有栏宽 override 共享的参考内容宽度:override 值语义上是"参考宽度下的宽度",
    /// 读取时按 参考宽→当前内容宽 等比例换算。持久化/恢复/拖拽/模式切换都走同一换算。
    column_width_reference_content_width: f32,
    pub(crate) terminal_emulator: TerminalChoice,
    pub(crate) terminal_panel: crate::terminal_panel::TerminalPanelState,
    pub(crate) selected_settings_category: SettingsCategory,
    pub(crate) context_menu_settings_page: ContextMenuSettingsPage,
    /// 设置里等着确认的恢复默认（确认框开着）。
    pub(crate) settings_reset: Option<crate::model::SettingsReset>,
    /// 设置页文件条目预览中悬停展开的组锚点;None = 无展开。
    pub(crate) context_menu_preview_expansion: Option<FileAreaMenuItem>,
    pub(crate) settings_subpage: Option<SettingsSubpage>,
    pub(crate) search_service: SearchServiceState,
    pub(crate) search_history_interaction: crate::model::SearchHistoryInteraction,
    /// 搜索框不在任何一条栏里时，Ctrl+F 把它临时叫到顶部末尾；失焦或 Esc 收回（有搜索结果时
    /// 由搜索结果撑着，见 `top_toolbar`）。
    pub(crate) summoned_search_box: bool,
    /// 正在主窗口里摆工具栏（右键「自定义工具栏…」进入）。
    pub(crate) toolbar_editing: Option<toolbar_editing::ToolbarEditing>,
    /// 工具栏按钮换上的图片，读好以后按路径记着。
    toolbar_pictures: toolbar_icons::ToolbarPictures,
    /// 搜索筛选栏上开着的下拉（一次只开一个）。
    pub(crate) search_filter_menu: Option<crate::model::SearchFilterMenu>,
    next_search_workspace_session_id: u64,
    focused_column_directory: Option<PathBuf>,
    last_pointer_clicked_column_directory: Option<PathBuf>,
    pub(crate) rename_input: String,
    rename_input_history: file_operations::RenameInputHistory,
    /// 执行端拒绝本次重命名的原因。只在 `begin_rename` 开始会话、输入变化、
    /// 被拒重开这三处改写，读取经 `rename_hint` 且要求会话仍在进行，
    /// 所以不会把上一次会话的原因带到新会话。
    rename_rejection: Option<::file_operations::RenameRejection>,
    global_error_notification: Option<global_error::GlobalErrorNotification>,
    next_global_error_notification_generation: u64,
    pub(crate) application_logs: ApplicationLogViewState,
    system_language: UiLanguage,
    /// 拖着标签、工具栏的项时指针在主窗口的哪里；还没拖过时没有。
    pub(crate) cursor_position: Option<Point>,
    pub(crate) main_window_width: f32,
    pub(crate) main_window_height: f32,
    /// 主窗口现在是不是在全屏放右侧面板的视频（宿主已切过去的状态，跟着引擎收敛）。
    main_window_video_fullscreen: bool,
    pub(crate) keyboard_modifiers: keyboard::Modifiers,
    pub(crate) shortcut_capture: Option<ShortcutCaptureState>,
    column_return_targets: HashMap<PathBuf, PathBuf>,
    pending_keyboard_column_focus: Option<PendingKeyboardColumnFocus>,
    pub(crate) operation_queue: FileOperationQueue,
    /// 状态库句柄（设置、浏览会话、关机提交从它派生）；启动后台打开，打开前为 `None`。
    pub(crate) state_database: Option<bennu_state::StateDatabase>,
    operation_history: FileOperationHistory,
    /// 动作文件夹最近一次读出来的内容；第一次读完之前是空的。
    pub(crate) action_library: crate::actions::ActionLibrary,
    pub(crate) action_runs: actions::ActionRuns,
    pub(crate) rules: actions::Rules,
    pub(crate) action_hint: Option<actions::ActionHint>,
    list_directory_summary_cache: crate::model::ListDirectorySummaryCache,
    user_preferences_save_in_flight: bool,
    pending_user_preferences_save: Option<config::UserPreferences>,
    /// 这个进程上次从库里读到或写下的设置：和它不一样的才是这个进程改的（见
    /// `preferences_sync`）。
    user_preferences_seen: config::UserPreferences,
    /// 同上，对 config.toml。
    app_config_seen: config::AppConfig,
    /// 启动时设置读不了或原数据没能备份时为 Blocked：写回会覆盖用户原来的设置。
    user_preferences_persistence: config::SettingsPersistence,
    /// 同上，对 config.toml。
    app_config_persistence: config::SettingsPersistence,
    pending_browser_session_save: bool,
    browser_session_saves_in_flight: usize,
    last_browser_session_save: Option<std::time::Instant>,
    next_tab_id: usize,
    /// 打字跳转的输入缓冲（同一时刻只有活动窗格在接收打字）。
    pub(crate) type_ahead: file_core::type_ahead::TypeAheadBuffer,
    /// vim 模式下字母层的状态（待定的第一个键、范围选择、`/` 跳转）。
    pub(crate) vim: crate::shortcuts::VimState,
    /// F1 快捷键一览开着。
    pub(crate) shortcut_help_open: bool,
    /// 本窗口最近关掉的标签页（快照，后关的在最后），Ctrl+Shift+T 依次恢复。只在内存里。
    closed_tabs: Vec<crate::model::BrowserTabSession>,
    next_pane_id: u64,
    application_theme: ApplicationTheme,
    /// 窗口图标是按哪种深浅给的。
    window_icon_appearance: AppearanceMode,
    application_shutdown_phase: ApplicationShutdownPhase,
    /// 还开着编辑窗口：主窗口关了也先不退。
    articles_open: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingKeyboardColumnFocus {
    pub(crate) pane_id: BrowserPaneId,
    pub(crate) directory: PathBuf,
    pub(crate) preferred_child: Option<PathBuf>,
}

impl FileBrowser {
    pub(crate) fn user_config(&self) -> &config::UserConfig {
        &self.user_config
    }

    /// 指针手势（拖拽起点、弹出菜单锚点）只会由指针事件触发，此时坐标必已
    /// 记录；键盘等没有指针的入口触发时退回窗口原点，这是整个应用唯一把
    /// "未知"折成坐标的地方。
    pub(crate) fn cursor_or_origin(&self) -> Point {
        self.cursor_position.unwrap_or(Point::ORIGIN)
    }

    pub(crate) fn active_language(&self) -> UiLanguage {
        self.user_config
            .language_setting
            .resolve(self.system_language)
    }

    /// 设置页缩略图用的颜色：和换上这套配色后真正的颜色同源。
    pub(crate) fn color_scheme_roles(
        &self,
        color_scheme: bennu_theme::ColorSchemePreset,
    ) -> bennu_theme::UiColorRoles {
        self.application_theme
            .scheme_roles(self.user_config.theme_mode, color_scheme)
    }

    pub(crate) fn matugen_colors_available(&self) -> bool {
        self.application_theme.matugen_available()
    }

    fn refresh_current_language(&self) {
        bennu_localization::set_current_language(self.active_language());
    }

    pub(crate) fn remote_list_thumbnail_downloads_enabled(&self) -> bool {
        self.user_config.network_list_thumbnail_downloads_enabled
    }

    pub(crate) fn preview_directory_expand_levels(&self) -> u8 {
        self.user_config.preview_directory_expand_levels
    }

    /// Tondo 外壳用：主窗口由 Tondo 开，这里只给它一个编号（状态机里按编号认主窗口）。跟着来的激活直接交上。
    pub(crate) fn boot_for_tondo(
        application_launch_request: ApplicationLaunchRequest,
        file_manager_activation: Option<Arc<DesktopActivationRuntime>>,
        initial_desktop_activation: Option<DesktopActivationEvent>,
        startup_rendering_environment: StartupRenderingEnvironment,
    ) -> (Self, Task<Message>) {
        let (browser, initial_tasks) = Self::new_with_main_window(
            config::ui_thread_startup_config(),
            window::Id::unique(),
            application_launch_request,
            file_manager_activation,
            startup_rendering_environment,
        );
        let activation = initial_desktop_activation
            .map(Message::DesktopActivationReceived)
            .map(Task::done)
            .unwrap_or_else(Task::none);
        (browser, Task::batch([initial_tasks, activation]))
    }

    #[cfg(test)]
    pub(crate) fn new(user_config: config::UserConfig) -> (Self, Task<Message>) {
        Self::new_with_launch_request(user_config, ApplicationLaunchRequest::ConfiguredStartup)
    }

    #[cfg(test)]
    pub(crate) fn new_with_launch_request(
        user_config: config::UserConfig,
        application_launch_request: ApplicationLaunchRequest,
    ) -> (Self, Task<Message>) {
        Self::new_with_main_window(
            user_config,
            window::Id::unique(),
            application_launch_request,
            None,
            StartupRenderingEnvironment::fast_default(
                crate::startup_rendering::StartupRenderingBackend::Gl,
            ),
        )
    }

    /// 启动时界面的深浅：系统深浅还没读到，和界面一样按浅色起步。
    fn startup_appearance(user_config: &config::UserConfig) -> AppearanceMode {
        ApplicationTheme::new(AppearanceMode::Light).effective_mode(user_config.theme_mode)
    }

    fn new_with_main_window(
        user_config: config::UserConfig,
        main_window: window::Id,
        application_launch_request: ApplicationLaunchRequest,
        file_manager_activation: Option<Arc<DesktopActivationRuntime>>,
        startup_rendering_environment: StartupRenderingEnvironment,
    ) -> (Self, Task<Message>) {
        startup_trace::mark_once("file_browser_new_started");
        // 认领主实例时用的可能是命令行的 `--new-window`；之后别的程序叫 `FileManager1` 时按设置走。
        if let Some(activation) = &file_manager_activation {
            activation.set_launch_window_policy(user_config.launch_window_policy.desktop());
        }
        let window_icon_appearance = Self::startup_appearance(&user_config);
        let placeholder_dir = PathBuf::from("/");
        let options = ScanOptions::default();
        let initial_view_mode = user_config.browser_view_mode;
        let (search_service, start_search_service) =
            Self::search_service_as_configured(&user_config);
        let mut initial_tab = BrowserTab::directory(0, placeholder_dir.clone());
        initial_tab.choose_view_mode(initial_view_mode);
        initial_tab.directory_order_phase = DirectoryOrderPhase::Ready {
            field: options.sort_field,
            direction: options.sort_direction,
        };
        // 引擎配置快照自 UserConfig 填充（此后每次偏好持久化同步刷新，
        // 见 config_persistence.rs），预览域行为参数单一来源仍是持久化层。
        let preview_engine_config = bennu_preview::engine::PreviewEngineConfig {
            directory_expand_levels: user_config.preview_directory_expand_levels,
            extension_rules: user_config.preview_extension_rules.clone(),
            size_limits: user_config.preview_size_limits,
        };
        let initial_pane = BrowserPane::new(BrowserPaneId::PRIMARY, initial_tab);
        let mut browser = Self {
            home_dir: placeholder_dir,
            trash_refresh: TrashRefreshState::default(),
            trash_batch_rescan_pending: false,
            hovered_entry: None,
            cursor_paste_directory: None,
            preview_engine: bennu_preview::engine::PreviewEngine::new(
                preview_engine_config,
                default_preview_size(PreviewWindowProfile::Regular),
            ),
            next_directory_metadata_request_generation: 1,
            directory_metadata_in_flight: Default::default(),
            entry_attribute_reads: Default::default(),
            folder_styles: Default::default(),
            git_status: Default::default(),
            entry_metadata_revision: 0,
            main_window,
            file_manager_activation,
            focused_window: main_window,
            system_focused_window: None,
            focused_side_window: None,
            thumbnail_cache: ThumbnailCache::new(thumbnails::thumbnail_cache_dir()),
            grid_shown: HashMap::new(),
            open_with: None,
            many_openings: None,
            super_box: None,
            super_box_commands: Default::default(),
            file_drop_prompt: None,
            admin_open_prompt: None,
            archive_creation: None,
            convert: None,
            launcher_editing: None,
            checksum: None,
            archive_extraction: None,
            archive_member_password: None,
            encrypted_unlock: None,
            space_shortage: std::collections::VecDeque::new(),
            network_address: None,
            network_address_attempts: 0,
            network_neighborhoods: Default::default(),
            batch_rename: None,
            advanced_new_folder: None,
            tag_editor: None,
            known_tags: Vec::new(),
            sidebar_tags: tags::SidebarTags::default(),
            menu_tags: tags::MenuTags::default(),
            incoming_orders: Default::default(),
            tag_writes: tags::TagWrites::default(),
            pending_created_entry_after: None,
            sidebar_locations: Vec::new(),
            shelf: shelf::Shelf::default(),
            own_drag: None,
            sidebar_devices: SidebarDeviceState::loading(),
            network_connections: NetworkConnectionState::default(),
            network_connection_editor: None,
            sidebar_width_when_shown: user_config.sidebar_width,
            right_dock: crate::right_dock::RightDock::new(user_config.right_dock.clone()),
            gallery_pictures: gallery::GalleryPictures::default(),
            gallery_neighbours: gallery_neighbours::GalleryNeighbours::default(),
            measured_main_window_preview: None,
            info_panel: info_panel::InfoPanelState::default(),
            menu_target: None,
            dock_hover: dock_hover::DockHoverState::default(),
            quick_actions: quick_actions_panel::QuickActionsPanel::default(),
            selection_traits: selection::SelectionTraitsCache::default(),
            folder_tree: None,
            renaming: None,
            pending_created_entry_rename: None,
            clipboard_batch: None,
            transfer_conflict: None,
            destructive_action_confirmation: None,
            settings_window: None,
            tondo_windows: None,
            tondo_windows_generation: 0,
            main_window_export: None,
            properties: None,
            properties_load_generation: 0,
            transfer_tasks: transfer::TransferTasks::default(),
            checked_devices: transfer::CheckedDevices::default(),
            local_send: None,
            local_send_page: transfer::LocalSendPage::Devices,
            transfer_history: transfer::TransferHistory::default(),
            link_receiving: transfer::LinkReceiving::default(),
            favorite_alias_inputs: HashMap::new(),
            transfer_runtime: None,
            local_send_inbox: transfer_service::LocalSendInbox::default(),
            transfer_receiver_role: transfer::ReceiverRole::Unclaimed,
            transfer_session: None,
            incoming_transfers: std::collections::VecDeque::new(),
            send_verification_shown: None,
            verification_look: transfer::VerificationLook::default(),
            incoming_messages: std::collections::VecDeque::new(),
            transfer_device_alias_input: String::new(),
            transfer_port_input: String::new(),
            transfer_pin_input: None,
            transfer_pin_invalid: false,
            transfer_port_invalid: false,
            transfer_download_dir_input: String::new(),
            transfer_download_dir_invalid: false,
            panes: vec![initial_pane],
            pane_layout: BrowserPaneLayout::Single {
                active: BrowserPaneId::PRIMARY,
            },
            pulled_tab: None,
            options: options.clone(),
            folder_sorts: crate::model::FolderSorts::default(),
            application_launch_request,
            startup_location: startup::StartupLocation::Unresolved,
            user_config: user_config.clone(),
            preview_size_limit_inputs: config::preview_size_limit_inputs(
                &user_config.preview_size_limits,
            ),
            preview_size_limit_errors: [const { None }; config::PreviewSizeLimitKind::ALL.len()],
            preview_extension_inputs: [const { String::new() }; 7],
            preview_extension_input_errors: [const { None }; 7],
            preview_extension_expanded: [false; 7],
            preview_directory_expand_levels_input: user_config
                .preview_directory_expand_levels
                .to_string(),
            preview_directory_expand_levels_error: None,
            startup_custom_directory_input: user_config
                .startup_custom_directory
                .to_string_lossy()
                .into_owned(),
            startup_custom_directory_error: None,
            pending_startup_directory_validation: None,
            startup_directory_validation_generation: 0,
            rendering_gpu_preference: user_config.rendering_gpu_preference,
            restart_notice_visible: false,
            troubleshooting_info_copied: false,
            installed_fonts: font_settings::InstalledFontList::default(),
            installed_terminals: Vec::new(),
            startup_rendering_environment,
            pending_renderer_restart_environment: None,
            address_editing: None,
            next_address_editing_session_id: 1,
            column_width_overrides: HashMap::new(),
            column_width_reference_content_width: MAIN_WINDOW_INITIAL_WIDTH,
            terminal_emulator: user_config.terminal_emulator.clone(),
            terminal_panel: crate::terminal_panel::TerminalPanelState::new(),
            selected_settings_category: SettingsCategory::General,
            context_menu_settings_page: ContextMenuSettingsPage::FileEntry,
            settings_reset: None,
            context_menu_preview_expansion: None,
            settings_subpage: None,
            search_service,
            search_history_interaction: crate::model::SearchHistoryInteraction::default(),
            summoned_search_box: false,
            toolbar_editing: None,
            toolbar_pictures: toolbar_icons::ToolbarPictures::new(),
            search_filter_menu: None,
            next_search_workspace_session_id: 1,
            focused_column_directory: None,
            last_pointer_clicked_column_directory: None,
            rename_input: String::new(),
            rename_input_history: file_operations::RenameInputHistory::default(),
            rename_rejection: None,
            global_error_notification: None,
            next_global_error_notification_generation: 0,
            application_logs: ApplicationLogViewState::new(
                crate::runtime_logging::journald_initialization_warning(),
            ),
            system_language: UiLanguage::English,
            cursor_position: None,
            main_window_video_fullscreen: false,
            main_window_width: MAIN_WINDOW_INITIAL_WIDTH,
            main_window_height: MAIN_WINDOW_INITIAL_HEIGHT,
            keyboard_modifiers: keyboard::Modifiers::default(),
            shortcut_capture: None,
            column_return_targets: HashMap::new(),
            pending_keyboard_column_focus: None,
            operation_queue: FileOperationQueue::new(),
            state_database: None,
            operation_history: FileOperationHistory::new(),
            action_library: crate::actions::ActionLibrary::empty(),
            action_runs: actions::ActionRuns::default(),
            rules: actions::Rules::default(),
            action_hint: None,
            list_directory_summary_cache: crate::model::ListDirectorySummaryCache::default(),
            user_preferences_save_in_flight: false,
            pending_user_preferences_save: None,
            user_preferences_seen: user_config.user_preferences(),
            app_config_seen: config::AppConfig::from_user_config(&user_config),
            user_preferences_persistence: config::SettingsPersistence::Writable,
            app_config_persistence: config::SettingsPersistence::Writable,
            pending_browser_session_save: false,
            browser_session_saves_in_flight: 0,
            last_browser_session_save: None,
            next_tab_id: 1,
            type_ahead: file_core::type_ahead::TypeAheadBuffer::default(),
            vim: crate::shortcuts::VimState::default(),
            shortcut_help_open: false,
            closed_tabs: Vec::new(),
            next_pane_id: 1,
            // 读到系统设置之前按浅色。
            application_theme: ApplicationTheme::new(AppearanceMode::Light),
            window_icon_appearance,
            application_shutdown_phase: ApplicationShutdownPhase::Running,
            articles_open: false,
        };
        browser.preview_engine.owner_window = Some(main_window);
        browser.refresh_current_language();
        browser.apply_media_preferences_to_preview();
        browser.refresh_column_width_reference_content_width();
        startup_trace::mark_once("file_browser_new_ready");
        let startup_rendering_environment = browser.startup_rendering_environment.clone();
        let thumbnail_cache_trimming = Task::future(thumbnails::keep_thumbnail_cache_trimmed(
            browser.thumbnail_cache.cache_dir().to_path_buf(),
        ))
        .discard();
        (
            browser,
            Task::batch([
                startup_environment_command(startup_rendering_environment),
                start_search_service,
                thumbnail_cache_trimming,
            ]),
        )
    }

    fn desktop_activation_subscription(&self) -> Option<Subscription<Message>> {
        let runtime = self.file_manager_activation.as_ref()?;
        self.accepts_desktop_requests()
            .then(|| desktop_activation_subscription(Arc::clone(runtime)))
    }

    /// 接收端只能取一次的流：窗口关了、活还在后台做时也留着。扔了再开窗口就接不上：收不到再次启动，终端不动，
    /// LocalSend 收不到东西。
    fn single_use_subscriptions(&self) -> Vec<Subscription<Message>> {
        let mut subscriptions = vec![
            self.terminal_events_subscription(),
            self.local_send_inbox.subscription(),
        ];
        subscriptions.extend(self.desktop_activation_subscription());
        // 常驻 LocalSend 服务事件：单流常驻，服务重启换代时重挂。
        if let Some(runtime) = &self.transfer_runtime {
            subscriptions.push(transfer_service::local_send_event_subscription(
                runtime.generation,
                runtime.events.share(),
            ));
        }
        subscriptions
    }

    pub(crate) fn subscription(&self) -> Subscription<Message> {
        if !self.application_shutdown_phase.is_running() {
            if self.application_shutdown_phase.is_draining() {
                // 驱动者是 Task::stream 命令,已脱离订阅生命周期,排空期间
                // 无需为它们保留订阅;终态消息照常送达 update 的排空分支。
                return Subscription::batch(self.single_use_subscriptions());
            }
            return Subscription::none();
        }

        let mut subscriptions: Vec<Subscription<Message>> = self
            .tondo_windows
            .as_ref()
            .map(|windows| windows.subscription())
            .into_iter()
            .collect();
        subscriptions.extend(self.single_use_subscriptions());
        if let Some(runtime) = &self.transfer_runtime {
            if self.waits_for_receiver_lock() {
                subscriptions.push(transfer::receiver_lock_subscription());
            }
            if self.shows_device_list() {
                subscriptions.push(transfer_service::device_list_watch_subscription(
                    runtime.generation,
                    runtime.handle.device_list_watch(),
                ));
            }
        }
        subscriptions.push(storage_change_subscription());
        subscriptions.extend(self.network_neighborhood_subscriptions());
        subscriptions.push(matugen_colors_subscription(
            config::matugen_theme_file_path(),
        ));
        subscriptions.push(system_mode_subscription());

        let include_hidden = self.options.include_hidden;
        let revealing = self.directories_listing_revealed_entries();
        subscriptions.extend(self.watched_directories().into_iter().map(|directory| {
            let passes_hidden = include_hidden || revealing.contains(directory.as_path());
            directory_watch_subscription(directory, passes_hidden)
        }));

        if self.settings_window.is_some()
            && self.selected_settings_category == crate::model::SettingsCategory::Index
            && !self.search_service.is_off()
        {
            subscriptions.push(
                Subscription::every(SEARCH_SERVICE_STATUS_REFRESH_INTERVAL)
                    .map(|_| Message::SearchServiceStatusRefreshRequested),
            );
        }

        if self.settings_window.is_some()
            && matches!(
                self.settings_subpage,
                Some(crate::model::SettingsSubpage::Logs)
            )
        {
            subscriptions.push(
                Subscription::every(APPLICATION_LOG_REFRESH_INTERVAL)
                    .map(|_| Message::ApplicationLogsRefreshRequested),
            );
        }

        if let Some(properties) = &self.properties {
            subscriptions.extend(
                properties
                    .watched_directories()
                    .into_iter()
                    .map(properties_watch_subscription),
            );
        }

        if self.has_trash_tab() {
            subscriptions.extend(
                // 回收站列表来自快照，任何变化都要重拉快照。
                file_core::trash_bin::trash_watch_directories()
                    .into_iter()
                    .map(|directory| directory_watch_subscription(directory, true)),
            );
        }

        // 拿其他 Bennu 进程改的设置:状态库有写入时重新读。
        if let Some(database) = self.state_database.as_ref() {
            subscriptions.push(state_database_subscription(database.path().to_path_buf()));
        }

        if !self.search_service.is_off() {
            subscriptions.push(known_tags_subscription());
        }
        subscriptions.extend(self.git_dir_watch_subscriptions());
        subscriptions.push(actions::action_library_subscription(self.active_language()));
        subscriptions.extend(self.rule_watch_subscriptions());

        if self.preview_engine.audio_preview_is_active() {
            subscriptions.push(Subscription::tondo(
                audio_preview_tick_subscription().map(Message::Preview),
            ));
        }

        // 预览中的文本文件被追加/改写时跟着变；没有文本预览时是空订阅。
        subscriptions.push(Subscription::tondo(
            self.preview_engine
                .text_file_watch_subscription()
                .map(Message::Preview),
        ));
        // 文件夹预览：监视根和展开的文件夹、测量在跑时的读数节拍；不是文件夹时是空订阅。
        subscriptions.push(Subscription::tondo(
            self.preview_engine
                .folder_preview_subscription()
                .map(Message::Preview),
        ));

        if self.preview_engine.video_preview_is_active() {
            subscriptions.push(Subscription::tondo(
                video_preview_tick_subscription().map(Message::Preview),
            ));
        }

        if let Some((path, generation, position)) =
            self.preview_engine.active_animated_image_preview_stream()
        {
            subscriptions.push(Subscription::tondo(
                animated_image_preview_subscription(path, generation, position)
                    .map(Message::Preview),
            ));
        }

        if let Some(segment) = self.preview_engine.active_video_preview_stream() {
            subscriptions.push(Subscription::tondo(
                video_preview_subscription(segment).map(Message::Preview),
            ));
        }

        Subscription::batch(subscriptions)
    }

    pub(crate) fn theme(&self, _window: window::Id) -> bennu_theme::UiColorRoles {
        self.application_theme
            .active(self.user_config.theme_mode, self.user_config.color_scheme)
    }

    /// 现在是深色（跟随系统时按系统）：Tondo 画的窗口跟着它。
    pub(crate) fn is_dark(&self) -> bool {
        self.theme(self.main_window).mode == AppearanceMode::Dark
    }
}
