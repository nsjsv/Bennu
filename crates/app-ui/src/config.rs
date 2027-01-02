use std::path::PathBuf;

use desktop_linux::TerminalChoice;
use file_core::{SortDirection, SortField};

use crate::model::{
    BrowserViewMode, ContextMenuPreferences, FileGroupingMode, LastSearchScope,
    ListDirectorySizeDisplayMode, SearchHistory,
};
use crate::network_connections::SavedNetworkConnection;
use crate::shortcuts::ShortcutConfig;
use bennu_theme::{AccentColor, ColorSchemePreset, ThemeMode};

mod app_config;
pub(crate) use app_config::{
    load_and_repair_app_config, load_app_config, save_app_config, AppConfig,
};
mod config_file;
mod renderer_probe_cache;
pub(crate) use renderer_probe_cache::{
    load_renderer_probe_cache, save_renderer_probe_cache, RendererProbeCacheRecord,
};
mod blank_double_click;
pub(crate) use blank_double_click::BlankDoubleClick;
pub(crate) mod column_width_adjust_mode;
pub(crate) use column_width_adjust_mode::{
    ColumnWidthAdjustMode, DEFAULT_COLUMN_WIDTH_ADJUST_MODE,
};
pub(crate) mod launch_window;
mod legacy_toml;
pub(crate) use launch_window::{
    stored_launch_window_policy, stored_terminal_emulator, LaunchWindowPolicy,
    DEFAULT_LAUNCH_WINDOW_POLICY,
};
pub(crate) mod startup;
pub(crate) use startup::StartupLocationPolicy;
mod settings_recovery;
#[cfg(test)]
pub(crate) use settings_recovery::ResetSettings;
pub(crate) use settings_recovery::{SettingsPersistence, SettingsRecovery, SettingsSource};
mod convert_defaults;
#[cfg(test)]
mod settings_recovery_tests;
mod stored_preferences;
mod unrecognized_settings;
pub(crate) use stored_preferences::{
    StoredContextMenuItemEntry, StoredContextMenuLayout, StoredContextMenuLayouts, StoredDockGroup,
    StoredFavoriteTransferDevice, StoredInfoPanel, StoredLastSearchScope, StoredListViewColumn,
    StoredMenuButtons, StoredRightDock, StoredShortcutOverride, StoredThemedToolbarIcon,
    StoredToolbarIcon, StoredToolbarIconSource, StoredToolbars, StoredUserPreferences,
    StoredVerifiedTransferDevice, StoredWindowControlPlacement,
    COLUMN_WIDTH_ADJUST_MODE_PER_COLUMN, COLUMN_WIDTH_ADJUST_MODE_UNIFORM,
    LAUNCH_WINDOW_POLICY_MERGE_INTO_EXISTING, LAUNCH_WINDOW_POLICY_OPEN_NEW_WINDOW,
};
mod updates;
pub(crate) use updates::{UpdateLastCheck, UpdatePreferences};
mod user_config_loading;
pub(crate) use user_config_loading::{
    load_user_config_for_app_config, read_user_preferences_without_repair,
    replace_damaged_state_database,
};
mod user_preferences;
pub(crate) use user_preferences::{save_user_preferences, stored_change, UserPreferences};

pub(super) const CONFIG_FILE_NAME: &str = file_core::app_dirs::APP_CONFIG_FILE_NAME;
const MATUGEN_THEME_FILE_NAME: &str = "matugen.toml";
const STATE_DATABASE_FILE_NAME: &str = "state.sqlite";

pub(crate) const DEFAULT_TERMINAL_EMULATOR: TerminalChoice = TerminalChoice::Automatic;
pub(crate) const DEFAULT_RENDERING_GPU_PREFERENCE: RenderingGpuPreference =
    RenderingGpuPreference::DisplayGpu;

// 纯搬移：侧边栏宽度契约（默认/夹取范围/归一化）与 SidebarFavoriteConfig
// 已下沉 bennu-sidebar（portal 侧栏与主程序共用同一组值）；re-export 维持
// crate::config::* 既有调用路径。
pub(crate) use bennu_sidebar::{
    normalize_sidebar_width, SidebarFavoriteConfig, DEFAULT_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH,
    MIN_SIDEBAR_WIDTH,
};
pub(crate) const DEFAULT_RIGHT_DOCK_WIDTH: f32 = 320.0;
pub(crate) const MIN_RIGHT_DOCK_WIDTH: f32 = 200.0;
pub(crate) const MAX_RIGHT_DOCK_WIDTH: f32 = 640.0;
pub(crate) const DEFAULT_RIGHT_PREVIEW_PREVIEW_RATIO: f32 = 0.7;
pub(crate) const MIN_RIGHT_PREVIEW_PREVIEW_RATIO: f32 = 0.25;
pub(crate) const MAX_RIGHT_PREVIEW_PREVIEW_RATIO: f32 = 1.0;
pub(crate) const MIN_COLUMN_WIDTH: f32 = 96.0;
pub(crate) const MAX_COLUMN_WIDTH: f32 = 960.0;
pub(crate) const MIN_VISIBLE_COLUMN_COUNT: usize = 3;
pub(crate) const DEFAULT_VISIBLE_COLUMN_COUNT: usize = 3;
pub(crate) const MAX_VISIBLE_COLUMN_COUNT: usize = 5;
pub(crate) const DEFAULT_ICON_GRID_SIZE: u32 = 96;
pub(crate) const MIN_ICON_GRID_SIZE: u32 = 64;
pub(crate) const MAX_ICON_GRID_SIZE: u32 = 192;
pub(crate) const ICON_GRID_SIZE_STEP: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ViewDensityLevel(u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewDensityStep {
    Increase,
    Decrease,
}

impl ViewDensityLevel {
    const MAX_INDEX: u8 = ((MAX_ICON_GRID_SIZE - MIN_ICON_GRID_SIZE) / ICON_GRID_SIZE_STEP) as u8;
    pub(crate) const DEFAULT: Self =
        Self(((DEFAULT_ICON_GRID_SIZE - MIN_ICON_GRID_SIZE) / ICON_GRID_SIZE_STEP) as u8);

    pub(crate) const fn from_index(index: u8) -> Self {
        Self(if index > Self::MAX_INDEX {
            Self::MAX_INDEX
        } else {
            index
        })
    }

    pub(crate) const fn index(self) -> u8 {
        self.0
    }

    pub(crate) const fn icon_grid_size(self) -> u32 {
        MIN_ICON_GRID_SIZE + self.0 as u32 * ICON_GRID_SIZE_STEP
    }

    pub(crate) fn scale(self) -> f32 {
        self.icon_grid_size() as f32 / DEFAULT_ICON_GRID_SIZE as f32
    }

    pub(crate) fn from_icon_grid_size(size: u32) -> Self {
        let size = normalize_icon_grid_size(size);
        let index = (size - MIN_ICON_GRID_SIZE + ICON_GRID_SIZE_STEP / 2) / ICON_GRID_SIZE_STEP;
        Self::from_index(index as u8)
    }

    pub(crate) const fn step(self, step: ViewDensityStep) -> Self {
        match step {
            ViewDensityStep::Increase => Self::from_index(self.0.saturating_add(1)),
            ViewDensityStep::Decrease => Self(self.0.saturating_sub(1)),
        }
    }
}

impl UserConfig {
    /// Icons 视图活动几何的唯一读取入口：图标大小只以档位保存。
    pub(crate) fn icons_icon_edge(&self) -> u32 {
        self.icons_view_density.icon_grid_size()
    }

    /// 大图里图标多大（逻辑像素）：格子的六成，旁边留白。
    pub(crate) fn icons_icon_side(&self) -> f32 {
        (self.icons_icon_edge() as f32 * 0.6).round()
    }

    /// 平铺里图标多大（逻辑像素，默认 48）、读多大的缩略图（高分屏上也够清楚）。
    pub(crate) fn tile_icon(&self) -> (f32, u32) {
        let edge = self.tiles_view_density.icon_grid_size();
        (edge as f32 / 2.0, edge)
    }

    /// 内容里图标多大（默认 36）、读多大的缩略图。
    pub(crate) fn content_icon(&self) -> (f32, u32) {
        let edge = self.content_view_density.icon_grid_size();
        ((edge * 3 / 8) as f32, edge * 3 / 4)
    }
}

// 纯搬移：UiLanguage 枚举本体已下沉 bennu-localization（翻译表按它
// 分派，语言设置解析在此仍需引用），re-export 维持
// crate::config::UiLanguage 既有路径；TOML 存取（UiLanguageSetting）
// 属 app-ui 存储域，留在本文件。
pub(crate) use bennu_localization::UiLanguage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UiLanguageSetting {
    System,
    English,
    Chinese,
}

impl UiLanguageSetting {
    pub(crate) fn from_config_value(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "english" => Some(Self::English),
            "chinese" => Some(Self::Chinese),
            _ => None,
        }
    }

    pub(crate) fn config_value(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::English => "english",
            Self::Chinese => "chinese",
        }
    }

    pub(crate) fn resolve(self, system_language: UiLanguage) -> UiLanguage {
        match self {
            Self::System => system_language,
            Self::English => UiLanguage::English,
            Self::Chinese => UiLanguage::Chinese,
        }
    }
}

/// 还没有标签清单时的那一份，照界面语言取名，先后记进 `order`。
pub(crate) fn first_tag_list(
    language: UiLanguageSetting,
    order: &mut bennu_sidebar::SidebarOrder,
) -> bennu_sidebar::TagList {
    let system = bennu_localization::detect_system_language();
    bennu_sidebar::TagList::first(language.resolve(system), order)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RenderingGpuPreference {
    DisplayGpu,
    HighPerformanceGpu,
}

impl RenderingGpuPreference {
    pub(crate) fn from_config_value(value: &str) -> Option<Self> {
        match value {
            "display" => Some(Self::DisplayGpu),
            "gpu" => Some(Self::HighPerformanceGpu),
            _ => None,
        }
    }

    pub(crate) fn config_value(self) -> &'static str {
        match self {
            Self::DisplayGpu => "display",
            Self::HighPerformanceGpu => "gpu",
        }
    }
}

pub(crate) fn browser_view_mode_from_config_value(value: &str) -> Option<BrowserViewMode> {
    match value {
        "columns" => Some(BrowserViewMode::Columns),
        "list" => Some(BrowserViewMode::List),
        "icons" => Some(BrowserViewMode::Icons),
        "gallery" => Some(BrowserViewMode::Gallery),
        "compact" => Some(BrowserViewMode::Compact),
        "tiles" => Some(BrowserViewMode::Tiles),
        "content" => Some(BrowserViewMode::Content),
        _ => None,
    }
}

pub(crate) fn browser_view_mode_config_value(view_mode: BrowserViewMode) -> &'static str {
    match view_mode {
        BrowserViewMode::Columns => "columns",
        BrowserViewMode::List => "list",
        BrowserViewMode::Icons => "icons",
        BrowserViewMode::Gallery => "gallery",
        BrowserViewMode::Compact => "compact",
        BrowserViewMode::Tiles => "tiles",
        BrowserViewMode::Content => "content",
    }
}

pub(crate) fn sort_field_from_config_value(value: &str) -> Option<SortField> {
    match value {
        "name" => Some(SortField::Name),
        "modified" => Some(SortField::Modified),
        "changed" => Some(SortField::Changed),
        "size" => Some(SortField::Size),
        "kind" => Some(SortField::Kind),
        _ => None,
    }
}

pub(crate) fn sort_field_config_value(field: SortField) -> &'static str {
    match field {
        SortField::Name => "name",
        SortField::Modified => "modified",
        SortField::Changed => "changed",
        SortField::Size => "size",
        SortField::Kind => "kind",
    }
}

pub(crate) fn sort_direction_from_config_value(value: &str) -> Option<SortDirection> {
    match value {
        "ascending" => Some(SortDirection::Ascending),
        "descending" => Some(SortDirection::Descending),
        _ => None,
    }
}

pub(crate) fn sort_direction_config_value(direction: SortDirection) -> &'static str {
    match direction {
        SortDirection::Ascending => "ascending",
        SortDirection::Descending => "descending",
    }
}

pub(crate) fn list_directory_size_display_mode_from_config_value(
    value: &str,
) -> Option<ListDirectorySizeDisplayMode> {
    ListDirectorySizeDisplayMode::from_config_value(value)
}

pub(crate) fn list_directory_size_display_mode_config_value(
    mode: ListDirectorySizeDisplayMode,
) -> &'static str {
    mode.config_value()
}

// 纯搬移：预览配置域（分类型大小上限/后缀规则/目录展开层级及其默认值
// 与归一化函数）已下沉 bennu-preview（preview_config 模块）；re-export
// 维持 crate::config::* 既有调用路径，TOML 键解析/写出仍在本 crate
// 存储域（user_preferences/legacy_toml）。
pub(crate) use bennu_preview::preview_config::{
    normalize_preview_directory_expand_levels, normalize_preview_extension, PreviewAutoClose,
    PreviewExtensionRules, PreviewFileSizeKind, PreviewFileSizeLimits, PreviewSizeLimitKind,
    DEFAULT_PREVIEW_DIRECTORY_EXPAND_LEVELS, MAX_PREVIEW_DIRECTORY_EXPAND_LEVELS,
};

#[derive(Debug, Clone)]
pub(crate) struct UserConfig {
    pub(crate) network_list_thumbnail_downloads_enabled: bool,
    pub(crate) preview_size_limits: PreviewFileSizeLimits,
    pub(crate) preview_directory_expand_levels: u8,
    pub(crate) preview_auto_close: PreviewAutoClose,
    pub(crate) preview_extension_rules: PreviewExtensionRules,
    /// 文本预览的字号缩放与自动换行。
    pub(crate) text_preview_view: bennu_preview::text_view::TextViewSettings,
    /// 音频、视频预览共用的音量（0.0–1.0）。
    pub(crate) media_preview_volume: f32,
    /// 音频播完之后做什么。
    pub(crate) media_end_action: bennu_preview::preview_config::MediaEndAction,
    pub(crate) show_hidden_files: bool,
    pub(crate) language_setting: UiLanguageSetting,
    pub(crate) sidebar_width: f32,
    pub(crate) right_dock: crate::right_dock::RightDockLayout,
    pub(crate) info_panel: crate::info_panel::InfoPanelPreferences,
    /// 文件夹树在主目录里时从主目录开始；关掉总从 `/` 开始。
    pub(crate) folder_tree_limit_to_home: bool,
    /// 停靠区的信息、预览面板跟着指针停稳的条目；关掉（默认）时只跟选中项。
    pub(crate) dock_shows_hovered_item: bool,
    pub(crate) sidebar_favorites: Option<Vec<SidebarFavoriteConfig>>,
    pub(crate) network_connections: Vec<SavedNetworkConnection>,
    pub(crate) terminal_emulator: TerminalChoice,
    /// 内嵌终端 shell;空串 = 跟随系统登录 shell。
    pub(crate) terminal_shell: String,
    /// 界面字体家族;空串 = 跟随系统。启动时生效。
    pub(crate) interface_font: String,
    /// 等宽字体家族(代码预览、终端);空串 = 跟随系统。启动时生效。
    pub(crate) monospace_font: String,
    /// 正文字号（`typography::TEXT_SIZE_CHOICES` 里的一档）；整个界面按它等比缩放，马上生效。
    pub(crate) interface_text_size: u16,
    pub(crate) rendering_gpu_preference: RenderingGpuPreference,
    /// 关着就不拉起索引服务（设置「索引」页的总开关）。
    pub(crate) search_index_enabled: bool,
    pub(crate) search_history: SearchHistory,
    pub(crate) super_box_history: crate::super_box::SuperBoxHistory,
    /// 超级输入框打开时的模式。
    pub(crate) super_box_mode: crate::super_box::BoxMode,
    /// 多栏视图里回车打开超级输入框找到的文件时去哪。
    pub(crate) super_box_found_in_columns: crate::super_box::FoundInColumns,
    /// 智能文件夹：存下的 `f:` 写法，侧栏里点开就是这样一次搜索。
    pub(crate) smart_folders: Vec<String>,
    /// 侧栏里各组、组里各项的先后：拖着换过的才记。
    pub(crate) sidebar_order: bennu_sidebar::SidebarOrder,
    /// 建过的、不在侧栏列的、常用的标签。
    pub(crate) tag_list: bennu_sidebar::TagList,
    /// 侧栏 LocalSend 下面的设备收起来了。
    pub(crate) sidebar_local_send_folded: bool,
    /// 侧栏「标签」一组收着，只剩小标题。
    pub(crate) sidebar_folded: bennu_sidebar::FoldedSections,
    /// 最近一次搜索的范围记忆；打开下一个搜索工作区时恢复为默认档。
    pub(crate) last_search_scope: Option<LastSearchScope>,
    pub(crate) theme_mode: ThemeMode,
    pub(crate) color_scheme: ColorSchemePreset,
    pub(crate) accent_color: AccentColor,
    /// 可点的控件上显示手形指针；关掉时只有真链接显示手形。
    pub(crate) hand_pointer_on_controls: bool,
    /// 关掉时所有窗口的动画直接到位；系统要少动画时，开着也直接到位。
    pub(crate) animations: bool,
    /// 窗口什么时候用显卡画。放视频的窗口不管选的哪个都用。
    pub(crate) gpu_use: bennu_tondo::GpuUse,
    pub(crate) updates: UpdatePreferences,
    /// 文件、文件夹图标用彩色的还是跟文字同色的线条图标。
    pub(crate) file_icon_style: bennu_theme::file_icons::FileIconStyle,
    pub(crate) browser_view_mode: BrowserViewMode,
    pub(crate) visible_column_count: usize,
    pub(crate) window_controls: crate::model::WindowControlsConfig,
    pub(crate) sidebar_style: bennu_theme::window_controls::SidebarStyle,
    pub(crate) window_transparency: bennu_theme::window_controls::WindowTransparency,
    pub(crate) corner_roundness: bennu_theme::window_controls::CornerRoundness,
    /// F9 隐藏后为 false；隐藏不改 `sidebar_width`，再显示时还是原来的宽度。
    pub(crate) sidebar_visible: bool,
    pub(crate) columns_view_density: ViewDensityLevel,
    pub(crate) list_view_density: ViewDensityLevel,
    pub(crate) icons_view_density: ViewDensityLevel,
    pub(crate) compact_view_density: ViewDensityLevel,
    pub(crate) tiles_view_density: ViewDensityLevel,
    pub(crate) content_view_density: ViewDensityLevel,
    pub(crate) list_view_preferences: crate::model::ListViewPreferences,
    pub(crate) list_directory_size_display_mode: ListDirectorySizeDisplayMode,
    /// 文件分组维度，全局一份（列表/大图共用，多栏不读）；默认无分组。
    pub(crate) file_grouping: FileGroupingMode,
    pub(crate) startup_location_policy: StartupLocationPolicy,
    pub(crate) startup_custom_directory: PathBuf,
    pub(crate) save_view_state: bool,
    pub(crate) shortcuts: ShortcutConfig,
    /// 字母层：打字跳转还是 vim 命令。
    pub(crate) letter_mode: crate::shortcuts::LetterMode,
    pub(crate) launch_window_policy: LaunchWindowPolicy,
    pub(crate) column_width_adjust_mode: ColumnWidthAdjustMode,
    pub(crate) blank_double_click: BlankDoubleClick,
    pub(crate) context_menus: ContextMenuPreferences,
    pub(crate) toolbars: crate::toolbar::ToolbarLayout,
    pub(crate) toolbar_icons: crate::toolbar::ToolbarIcons,
    /// 传输接收保存目录;None = 使用默认 ~/Downloads。
    pub(crate) transfer_download_dir: Option<PathBuf>,
    /// 本机对外设备显示名;None = 使用 hostname。
    pub(crate) transfer_device_alias: Option<String>,
    /// 收藏的 LocalSend 设备:发来的文件自动接收,发送时一直在列表里。
    pub(crate) transfer_favorite_devices: Vec<FavoriteTransferDevice>,
    pub(crate) transfer_verified_devices: Vec<crate::app::transfer::VerifiedTransferDevice>,
    /// 接收文件开关;关掉后不监听接收端口、不在网络上露面,发现与直推照常。
    pub(crate) transfer_receive_enabled: bool,
    /// 发现与接收共用的 LocalSend 端口;只存 `transfer_port_from` 认可的值。
    pub(crate) transfer_port: u16,
    pub(crate) transfer_accept_mode: TransferAcceptMode,
    /// 别人发文件进来要输的 PIN;None = 不要。只存 `transfer_receive_pin_from` 认可的值。
    pub(crate) transfer_receive_pin: Option<String>,
    /// 转换对话框每类媒体上次提交的选项。
    pub(crate) convert_defaults: crate::model::ConvertDefaults,
    /// 转换对话框里用户存的预设。
    pub(crate) convert_presets: Vec<crate::model::ConvertPreset>,
}

/// 谁发来的文件不用确认就收;默认收藏自动收(合并收藏前"信任设备自动收"的行为)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferAcceptMode {
    AskEveryone,
    AcceptFavorites,
    AcceptEveryone,
}

impl TransferAcceptMode {
    pub(crate) const ALL: [Self; 3] = [
        Self::AskEveryone,
        Self::AcceptFavorites,
        Self::AcceptEveryone,
    ];

    pub(crate) fn config_value(self) -> &'static str {
        match self {
            Self::AskEveryone => "ask_everyone",
            Self::AcceptFavorites => "accept_favorites",
            Self::AcceptEveryone => "accept_everyone",
        }
    }

    pub(crate) fn from_config_value(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.config_value() == value)
    }
}

/// PIN 能否保存:去掉前后空格后非空。读配置与设置页保存共用这一条规则(多敲的空格
/// 别人念不出来,对不上)。
pub(crate) fn transfer_receive_pin_from(input: &str) -> Option<String> {
    let pin = input.trim();
    (!pin.is_empty()).then(|| pin.to_owned())
}

/// 用户可选的 LocalSend 端口:1024 以下在 Linux 上要特权才能绑定。
pub(crate) const TRANSFER_PORT_RANGE: std::ops::RangeInclusive<u16> = 1024..=u16::MAX;

/// 端口能否用作 LocalSend 端口;读配置与设置页提交共用这一条规则。
pub(crate) fn transfer_port_from(port: u16) -> Option<u16> {
    TRANSFER_PORT_RANGE.contains(&port).then_some(port)
}

/// 收藏的 LocalSend 设备:按证书指纹认人(大写 hex,读配置时已规范)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FavoriteTransferDevice {
    pub(crate) fingerprint: String,
    /// 显示名;`custom_alias` 为 false 时跟着对方设备名变(同官方 `customAlias`)。
    pub(crate) alias: String,
    pub(crate) custom_alias: bool,
    /// 最后一次见到它的地址(IP + 它的端口);升级来的旧信任设备还没有。
    pub(crate) address: Option<std::net::SocketAddr>,
    /// 对方自报的设备类型(mobile/desktop/…):不在线时也要按它选图标;还没见过时 None。
    pub(crate) device_type: Option<String>,
    pub(crate) added_at: String,
    /// 侧栏 LocalSend 下面不列它；LocalSend 窗口、工具栏里照样有。
    pub(crate) hidden_in_sidebar: bool,
}

pub(crate) fn default_state_database_path() -> PathBuf {
    file_core::app_dirs::app_data_dir().join(STATE_DATABASE_FILE_NAME)
}

pub(crate) fn default_user_config() -> UserConfig {
    let mut sidebar_order = Default::default();
    let tag_list = first_tag_list(UiLanguageSetting::System, &mut sidebar_order);
    UserConfig {
        network_list_thumbnail_downloads_enabled: false,
        preview_size_limits: PreviewFileSizeLimits::with_default_limits(),
        preview_directory_expand_levels: DEFAULT_PREVIEW_DIRECTORY_EXPAND_LEVELS,
        preview_auto_close: PreviewAutoClose::default(),
        preview_extension_rules: PreviewExtensionRules::default_rules(),
        text_preview_view: bennu_preview::text_view::TextViewSettings::default(),
        media_preview_volume: bennu_preview::preview_config::DEFAULT_MEDIA_PREVIEW_VOLUME,
        media_end_action: bennu_preview::preview_config::MediaEndAction::Stop,
        show_hidden_files: false,
        language_setting: UiLanguageSetting::System,
        sidebar_width: DEFAULT_SIDEBAR_WIDTH,
        right_dock: crate::right_dock::RightDockLayout::default(),
        info_panel: crate::info_panel::InfoPanelPreferences::default(),
        folder_tree_limit_to_home: true,
        dock_shows_hovered_item: false,
        sidebar_favorites: None,
        network_connections: Vec::new(),
        terminal_emulator: DEFAULT_TERMINAL_EMULATOR,
        terminal_shell: String::new(),
        interface_font: String::new(),
        monospace_font: String::new(),
        interface_text_size: bennu_theme::typography::DEFAULT_TEXT_SIZE,
        rendering_gpu_preference: DEFAULT_RENDERING_GPU_PREFERENCE,
        search_index_enabled: file_search::SEARCH_INDEX_ENABLED_BY_DEFAULT,
        search_history: SearchHistory::default(),
        super_box_history: Default::default(),
        super_box_mode: crate::super_box::BoxMode::Search,
        super_box_found_in_columns: crate::super_box::FoundInColumns::ExpandFromFirstColumn,
        smart_folders: Vec::new(),
        sidebar_order,
        tag_list,
        sidebar_local_send_folded: false,
        sidebar_folded: Default::default(),
        last_search_scope: None,
        theme_mode: ThemeMode::Automatic,
        color_scheme: ColorSchemePreset::Default,
        accent_color: AccentColor::default(),
        hand_pointer_on_controls: false,
        animations: true,
        gpu_use: bennu_tondo::GpuUse::default(),
        updates: UpdatePreferences::default(),
        file_icon_style: bennu_theme::file_icons::FileIconStyle::Colored,
        browser_view_mode: BrowserViewMode::Columns,
        visible_column_count: DEFAULT_VISIBLE_COLUMN_COUNT,
        window_controls: crate::model::WindowControlsConfig::default(),
        sidebar_style: bennu_theme::window_controls::SidebarStyle::Embedded,
        window_transparency: bennu_theme::window_controls::WindowTransparency::default(),
        corner_roundness: bennu_theme::window_controls::CornerRoundness::default(),
        sidebar_visible: true,
        columns_view_density: ViewDensityLevel::DEFAULT,
        list_view_density: ViewDensityLevel::DEFAULT,
        icons_view_density: ViewDensityLevel::DEFAULT,
        compact_view_density: ViewDensityLevel::DEFAULT,
        tiles_view_density: ViewDensityLevel::DEFAULT,
        content_view_density: ViewDensityLevel::DEFAULT,
        list_view_preferences: crate::model::ListViewPreferences::default(),
        list_directory_size_display_mode: ListDirectorySizeDisplayMode::ItemCount,
        file_grouping: FileGroupingMode::None,
        startup_location_policy: StartupLocationPolicy::Home,
        startup_custom_directory: file_core::app_dirs::home_dir(),
        save_view_state: false,
        launch_window_policy: DEFAULT_LAUNCH_WINDOW_POLICY,
        column_width_adjust_mode: DEFAULT_COLUMN_WIDTH_ADJUST_MODE,
        blank_double_click: BlankDoubleClick::DEFAULT,
        shortcuts: ShortcutConfig::default(),
        letter_mode: crate::shortcuts::LetterMode::TypeToJump,
        context_menus: crate::model::ContextMenuPreferences::defaults(),
        toolbars: crate::toolbar::ToolbarLayout::default(),
        toolbar_icons: crate::toolbar::ToolbarIcons::default(),
        transfer_download_dir: None,
        transfer_device_alias: None,
        transfer_favorite_devices: Vec::new(),
        transfer_verified_devices: Vec::new(),
        transfer_receive_enabled: true,
        transfer_port: local_send::DEFAULT_PORT,
        transfer_accept_mode: TransferAcceptMode::AcceptFavorites,
        transfer_receive_pin: None,
        convert_defaults: crate::model::ConvertDefaults::default(),
        convert_presets: Vec::new(),
    }
}

pub(crate) fn ui_thread_startup_config() -> UserConfig {
    UserConfig {
        network_list_thumbnail_downloads_enabled: false,
        preview_size_limits: PreviewFileSizeLimits::with_default_limits(),
        preview_directory_expand_levels: DEFAULT_PREVIEW_DIRECTORY_EXPAND_LEVELS,
        preview_auto_close: PreviewAutoClose::default(),
        preview_extension_rules: PreviewExtensionRules::default_rules(),
        text_preview_view: bennu_preview::text_view::TextViewSettings::default(),
        media_preview_volume: bennu_preview::preview_config::DEFAULT_MEDIA_PREVIEW_VOLUME,
        media_end_action: bennu_preview::preview_config::MediaEndAction::Stop,
        show_hidden_files: false,
        language_setting: UiLanguageSetting::System,
        sidebar_width: DEFAULT_SIDEBAR_WIDTH,
        right_dock: crate::right_dock::RightDockLayout::default(),
        info_panel: crate::info_panel::InfoPanelPreferences::default(),
        folder_tree_limit_to_home: true,
        dock_shows_hovered_item: false,
        sidebar_favorites: None,
        network_connections: Vec::new(),
        terminal_emulator: DEFAULT_TERMINAL_EMULATOR,
        terminal_shell: String::new(),
        interface_font: String::new(),
        monospace_font: String::new(),
        interface_text_size: bennu_theme::typography::DEFAULT_TEXT_SIZE,
        rendering_gpu_preference: DEFAULT_RENDERING_GPU_PREFERENCE,
        // 读到配置文件之前不碰搜索服务：这里写开，关了索引的人每次启动都会先去拉服务。
        search_index_enabled: false,
        search_history: SearchHistory::default(),
        super_box_history: Default::default(),
        super_box_mode: crate::super_box::BoxMode::Search,
        super_box_found_in_columns: crate::super_box::FoundInColumns::ExpandFromFirstColumn,
        smart_folders: Vec::new(),
        sidebar_order: Default::default(),
        tag_list: Default::default(),
        sidebar_local_send_folded: false,
        sidebar_folded: Default::default(),
        last_search_scope: None,
        theme_mode: ThemeMode::Automatic,
        color_scheme: ColorSchemePreset::Default,
        accent_color: AccentColor::default(),
        hand_pointer_on_controls: false,
        animations: true,
        gpu_use: bennu_tondo::GpuUse::default(),
        updates: UpdatePreferences::default(),
        file_icon_style: bennu_theme::file_icons::FileIconStyle::Colored,
        browser_view_mode: BrowserViewMode::Columns,
        visible_column_count: DEFAULT_VISIBLE_COLUMN_COUNT,
        window_controls: crate::model::WindowControlsConfig::default(),
        sidebar_style: bennu_theme::window_controls::SidebarStyle::Embedded,
        window_transparency: bennu_theme::window_controls::WindowTransparency::default(),
        corner_roundness: bennu_theme::window_controls::CornerRoundness::default(),
        sidebar_visible: true,
        columns_view_density: ViewDensityLevel::DEFAULT,
        list_view_density: ViewDensityLevel::DEFAULT,
        icons_view_density: ViewDensityLevel::DEFAULT,
        compact_view_density: ViewDensityLevel::DEFAULT,
        tiles_view_density: ViewDensityLevel::DEFAULT,
        content_view_density: ViewDensityLevel::DEFAULT,
        list_view_preferences: crate::model::ListViewPreferences::default(),
        list_directory_size_display_mode: ListDirectorySizeDisplayMode::ItemCount,
        file_grouping: FileGroupingMode::None,
        startup_location_policy: StartupLocationPolicy::Home,
        startup_custom_directory: PathBuf::new(),
        save_view_state: false,
        shortcuts: ShortcutConfig::default(),
        letter_mode: crate::shortcuts::LetterMode::TypeToJump,
        context_menus: ContextMenuPreferences::defaults(),
        toolbars: crate::toolbar::ToolbarLayout::default(),
        toolbar_icons: crate::toolbar::ToolbarIcons::default(),
        launch_window_policy: DEFAULT_LAUNCH_WINDOW_POLICY,
        column_width_adjust_mode: DEFAULT_COLUMN_WIDTH_ADJUST_MODE,
        blank_double_click: BlankDoubleClick::DEFAULT,
        transfer_download_dir: None,
        transfer_device_alias: None,
        transfer_favorite_devices: Vec::new(),
        transfer_verified_devices: Vec::new(),
        transfer_receive_enabled: true,
        transfer_port: local_send::DEFAULT_PORT,
        transfer_accept_mode: TransferAcceptMode::AcceptFavorites,
        transfer_receive_pin: None,
        convert_defaults: crate::model::ConvertDefaults::default(),
        convert_presets: Vec::new(),
    }
}

pub(crate) fn normalize_column_width(width: f32) -> f32 {
    if width.is_finite() {
        width.clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH)
    } else {
        MIN_COLUMN_WIDTH
    }
}

pub(crate) fn normalize_right_dock_width(width: f32) -> f32 {
    if width.is_finite() {
        width.clamp(MIN_RIGHT_DOCK_WIDTH, MAX_RIGHT_DOCK_WIDTH)
    } else {
        DEFAULT_RIGHT_DOCK_WIDTH
    }
}

/// 存储边的比例合法性归一;信息区 120px 保底依赖运行期窗高,由
/// app 层读取侧按当前窗高再夹取,这里只挡非法值(非有限/越界)。
pub(crate) fn normalize_right_preview_preview_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() {
        ratio.clamp(
            MIN_RIGHT_PREVIEW_PREVIEW_RATIO,
            MAX_RIGHT_PREVIEW_PREVIEW_RATIO,
        )
    } else {
        DEFAULT_RIGHT_PREVIEW_PREVIEW_RATIO
    }
}

pub(crate) fn normalize_icon_grid_size(size: u32) -> u32 {
    size.clamp(MIN_ICON_GRID_SIZE, MAX_ICON_GRID_SIZE)
}

pub(crate) fn normalize_visible_column_count(count: usize) -> usize {
    count.clamp(MIN_VISIBLE_COLUMN_COUNT, MAX_VISIBLE_COLUMN_COUNT)
}

pub(crate) fn preview_size_limit_inputs(
    limits: &PreviewFileSizeLimits,
) -> [String; PreviewSizeLimitKind::ALL.len()] {
    PreviewSizeLimitKind::ALL
        .map(|kind| bennu_localization::format_file_size_exact(limits.limit(kind)))
}

pub(crate) fn matugen_theme_file_path() -> PathBuf {
    file_core::app_dirs::app_config_dir().join(MATUGEN_THEME_FILE_NAME)
}

pub(crate) fn toml_string<'a>(document: &'a toml::Table, key: &str) -> Option<&'a str> {
    document
        .get(key)
        .and_then(toml::Value::as_str)
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod view_density_tests {
    use super::*;

    #[test]
    fn levels_map_all_sizes_and_clamp_inputs() {
        for (index, size) in [64, 80, 96, 112, 128, 144, 160, 176, 192]
            .into_iter()
            .enumerate()
        {
            let level = ViewDensityLevel::from_index(index as u8);
            assert_eq!((level.index(), level.icon_grid_size()), (index as u8, size));
        }

        assert_eq!(ViewDensityLevel::DEFAULT.index(), 2);
        assert_eq!(ViewDensityLevel::DEFAULT.scale(), 1.0);
        assert_eq!(ViewDensityLevel::from_index(u8::MAX).index(), 8);
        assert_eq!(ViewDensityLevel::from_icon_grid_size(0).index(), 0);
        assert_eq!(ViewDensityLevel::from_icon_grid_size(71).index(), 0);
        assert_eq!(ViewDensityLevel::from_icon_grid_size(72).index(), 1);
        assert_eq!(ViewDensityLevel::from_icon_grid_size(u32::MAX).index(), 8);
    }

    #[test]
    fn stepping_uses_direction_and_stops_at_boundaries() {
        assert_eq!(
            ViewDensityLevel::from_index(0)
                .step(ViewDensityStep::Decrease)
                .index(),
            0
        );
        assert_eq!(
            ViewDensityLevel::from_index(0)
                .step(ViewDensityStep::Increase)
                .index(),
            1
        );
        assert_eq!(
            ViewDensityLevel::from_index(8)
                .step(ViewDensityStep::Increase)
                .index(),
            8
        );
        assert_eq!(
            ViewDensityLevel::from_index(8)
                .step(ViewDensityStep::Decrease)
                .index(),
            7
        );
    }
}

#[cfg(test)]
mod tests;
