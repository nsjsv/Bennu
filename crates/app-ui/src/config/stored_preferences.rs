//! 设置文档在 `state.sqlite` 里的存储形态。字段名、缺省值与旧数据兼容规则一字不改：
//! 用户磁盘上的旧设置行必须原样可读。存储层（bennu-state）只认"一个 JSON 对象"，
//! 字段有哪些是这里的事。

use std::path::Path;

use bennu_preview::preview_config::StoredPreviewPreferences;
use bennu_sidebar::{StoredNetworkConnection, StoredSidebarFavorite};
use bennu_state::StoredPath;
use serde::{Deserialize, Serialize};

const DEFAULT_VIEW_DENSITY_INDEX: u8 = 2;

/// StoredUserPreferences.launch_window_policy 的合法取值。
pub(crate) const LAUNCH_WINDOW_POLICY_MERGE_INTO_EXISTING: &str = "merge_into_existing";
pub(crate) const LAUNCH_WINDOW_POLICY_OPEN_NEW_WINDOW: &str = "open_new_window";

/// StoredUserPreferences.column_width_adjust_mode 的合法取值。
pub(crate) const COLUMN_WIDTH_ADJUST_MODE_PER_COLUMN: &str = "per_column";
pub(crate) const COLUMN_WIDTH_ADJUST_MODE_UNIFORM: &str = "uniform";

/// 信息面板：字段按存储名（`InfoField::storage_name`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredInfoPanel {
    pub hidden_fields: Vec<String>,
}

/// 右侧停靠区：从上到下几格，每格的面板按存储名（`DockPanel::storage_name`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredRightDock {
    pub visible: bool,
    pub width: f64,
    pub locked: bool,
    pub groups: Vec<StoredDockGroup>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredDockGroup {
    pub panels: Vec<String>,
    pub active: u32,
    pub portion: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredToolbars {
    /// 只有一行时就是整条；有第二行时是第一行（旧版本读到的就是这一行）。
    pub top: Vec<String>,
    pub bottom: Vec<String>,
    /// 第二行。后加的：没有这个键的旧数据读成空的，就是一行。
    #[serde(default)]
    pub top_second_row: Vec<String>,
    #[serde(default)]
    pub bottom_second_row: Vec<String>,
    /// 动作、收藏设备换上的图标。后加的：没有这个键的旧数据读成空的。
    #[serde(default)]
    pub icons: Vec<StoredToolbarIcon>,
    /// 换成图标主题里的图标的。不放进 `icons`：旧版本在那里碰到没见过的种类，整份工具栏设置都读不
    /// 出来；没见过的键它跳过。
    #[serde(default)]
    pub themed_icons: Vec<StoredThemedToolbarIcon>,
}

/// `item` 是项的存储名（和 `top` / `bottom` 里的一样）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredToolbarIcon {
    pub item: String,
    #[serde(flatten)]
    pub icon: StoredToolbarIconSource,
}

/// `name` 是主题里的图标名。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredThemedToolbarIcon {
    pub item: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum StoredToolbarIconSource {
    /// 内置图标的存储名（`PICKABLE_SYMBOLS`）。
    Symbol {
        name: String,
    },
    Picture {
        path: StoredPath,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredUserPreferences {
    pub network_list_thumbnail_downloads_enabled: bool,
    /// 空格预览偏好（大小上限/后缀规则/目录展开层级）。serde flatten 保持
    /// 键在文档顶层、顺序与 null 形态不变（JSON 字节级兼容）；「存储形态
    /// → 域类型」的迁移组合语义单源在 bennu-preview::preview_config。
    #[serde(flatten)]
    pub preview: StoredPreviewPreferences,
    pub show_hidden_files: bool,
    #[serde(default = "default_language_setting")]
    pub language_setting: String,
    pub sidebar_width: f64,
    /// 信息面板关掉的字段;None = 还没改过,用默认。
    #[serde(default)]
    pub info_panel: Option<StoredInfoPanel>,
    /// 文件夹树只限主目录；None = 还没改过，用默认。
    #[serde(default)]
    pub folder_tree_limit_to_home: Option<bool>,
    /// 停靠区面板跟不跟指针停稳的条目；None = 还没改过，用默认。
    #[serde(default)]
    pub dock_shows_hovered_item: Option<bool>,
    /// 右侧停靠区布局;None = 0.4.7 及以前的数据,由下面三个旧键换算。
    #[serde(default)]
    pub right_dock: Option<StoredRightDock>,
    /// 0.4.7 及以前的右侧面板（预览在上、信息在下）。只读：`right_dock` 缺失时换算成
    /// 同样子的布局，写回时不再出现这三个键。
    #[serde(default, skip_serializing)]
    pub right_preview_panel_open: bool,
    #[serde(default, skip_serializing)]
    pub right_preview_panel_width: Option<f64>,
    #[serde(default, skip_serializing)]
    pub right_preview_preview_ratio: Option<f64>,
    pub sidebar_favorites: Option<Vec<StoredSidebarFavorite>>,
    pub network_connections: Vec<StoredNetworkConnection>,
    pub terminal_emulator: String,
    /// 内嵌终端使用的 shell;None 为旧版本数据,读取端回退系统登录 shell。
    #[serde(default)]
    pub terminal_shell: Option<String>,
    /// 界面、等宽字体家族;None 为旧版本数据,空串 = 跟随系统。文件选择对话框也读这两个键。
    #[serde(default)]
    pub interface_font: Option<String>,
    #[serde(default)]
    pub monospace_font: Option<String>,
    /// 正文字号（像素）；None 为旧版本数据，用默认字号。文件选择对话框也读这个键。
    #[serde(default)]
    pub interface_text_size: Option<u16>,
    /// 复制移动校验设置已经删了,这个键不再读。旧版本没有它就读不了整份设置,
    /// 所以照旧写旧的默认值,降级回去设置不丢。
    #[serde(default)]
    pub file_operation_verification: String,
    pub browser_view_mode: String,
    /// 旧版本用边长而不是档位保存图标大小。只读：`icons_view_density` 缺失时
    /// 由读取端换算成档位，写回时不再出现这个键。
    #[serde(default, skip_serializing)]
    pub icon_grid_size: Option<u32>,
    #[serde(default)]
    pub columns_view_density: Option<u8>,
    #[serde(default)]
    pub list_view_density: Option<u8>,
    #[serde(default)]
    pub icons_view_density: Option<u8>,
    #[serde(default)]
    pub compact_view_density: Option<u8>,
    #[serde(default)]
    pub tiles_view_density: Option<u8>,
    #[serde(default)]
    pub content_view_density: Option<u8>,
    #[serde(default = "default_visible_column_count")]
    pub visible_column_count: u32,
    pub startup_location: String,
    pub startup_custom_directory: StoredPath,
    pub save_view_state: bool,
    /// 0.4.6 及以前：全部快捷键，每个动作一个键。只读，读到后换算成
    /// `shortcut_overrides`，写回时不再出现这个键。
    #[serde(default, skip_serializing)]
    pub shortcuts: Vec<StoredShortcutBinding>,
    /// 用户改过的快捷键（没改过的动作不在里面）。`None` = 旧版本写的数据，看 `shortcuts`。
    #[serde(default)]
    pub shortcut_overrides: Option<Vec<StoredShortcutOverride>>,
    #[serde(default = "default_letter_keys")]
    pub letter_keys: String,
    #[serde(default = "default_stored_list_view_columns")]
    pub list_view_columns: Vec<StoredListViewColumn>,
    #[serde(default = "default_list_sort_field")]
    pub list_sort_field: String,
    #[serde(default = "default_list_sort_direction")]
    pub list_sort_direction: String,
    #[serde(default = "default_list_directory_size_display_mode")]
    pub list_directory_size_display_mode: String,
    /// 文件分组维度（app 层 FileGroupingMode 的持久化串）；None = 旧版本
    /// 数据，读取端回退无分组。独立字段是全局单值，无需嵌套结构。
    #[serde(default)]
    pub file_grouping: Option<String>,
    #[serde(default = "default_stored_window_controls")]
    pub window_controls: Vec<StoredWindowControlPlacement>,
    /// 带侧栏的窗口里侧栏的样子：`embedded`（贴边平铺）/ `floating`（圆角卡片）。
    #[serde(default = "default_sidebar_style")]
    pub sidebar_style: String,
    /// 窗口底看得见后面百分之几，0 不透明。
    #[serde(default = "default_window_transparency")]
    pub window_transparency: u8,
    #[serde(default = "default_corner_roundness")]
    pub corner_roundness: u8,
    #[serde(default = "default_sidebar_visible")]
    pub sidebar_visible: bool,
    #[serde(default)]
    pub search_history: Vec<String>,
    /// 最近一次搜索使用的范围;None = 旧版本数据或从未搜索，读取端按
    /// 未记录处理。
    #[serde(default)]
    pub last_search_scope: Option<StoredLastSearchScope>,
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    #[serde(default = "default_color_scheme")]
    pub color_scheme: String,
    /// 自己挑的强调色；None = 还没挑过，跟着配色。
    #[serde(default)]
    pub accent_color: Option<String>,
    /// 可点的控件上显示手形指针；None = 还没改过，用默认（关）。
    #[serde(default)]
    pub hand_pointer_on_controls: Option<bool>,
    /// 界面动画；None = 还没改过，用默认（开）。
    #[serde(default)]
    pub animations: Option<bool>,
    /// 只有开和关时写下的，只读不写；选过以后看 `gpu_use`。
    #[serde(default)]
    pub gpu_acceleration: bool,
    /// `smart` / `always` / `off`；None = 还没选过，看上面那个。
    #[serde(default)]
    pub gpu_use: Option<String>,
    /// 文件、文件夹图标：`colored`（彩色）/ `monochrome`（跟文字同色的线条图标）；None = 旧版本
    /// 数据，读取端用默认的彩色。
    #[serde(default)]
    pub file_icon_style: Option<String>,
    #[serde(default = "default_launch_window_policy")]
    pub launch_window_policy: String,
    /// 多栏视图栏宽的调整方式;缺省 = 每栏独立(旧数据行为)。
    #[serde(default = "default_column_width_adjust_mode")]
    pub column_width_adjust_mode: String,
    /// 各右键菜单的项顺序与可见性;None = 旧版本数据,读取端回退内置默认。
    #[serde(default)]
    pub context_menu_layouts: Option<StoredContextMenuLayouts>,
    /// 上下两条工具栏摆的项（`ToolbarItem` 的存储名）；None = 跟着默认布局走，以后默认改了
    /// 也跟上。
    #[serde(default)]
    pub toolbars: Option<StoredToolbars>,
    /// 传输接收保存目录;None = 未设置,读取端回退 ~/Downloads。
    #[serde(default)]
    pub transfer_download_dir: Option<StoredPath>,
    /// 本机对外设备显示名;None = 未设置,读取端回退 hostname。
    #[serde(default)]
    pub transfer_device_alias: Option<String>,
    /// 收藏的 LocalSend 设备(按 fingerprint)。键名沿用合并前的"信任设备":表还是
    /// 那张表,旧版本 Bennu 读回来照样是信任设备(新增字段它会忽略)。
    #[serde(default)]
    pub transfer_trusted_devices: Vec<StoredFavoriteTransferDevice>,
    /// 用户对照过、确认是那台的设备。
    #[serde(default)]
    pub transfer_verified_devices: Vec<StoredVerifiedTransferDevice>,
    /// 接收文件开关;缺省 = 开,旧数据升级后行为不变。
    #[serde(default = "default_transfer_receive_enabled")]
    pub transfer_receive_enabled: bool,
    /// LocalSend 端口;缺省 = 协议默认端口。范围由读取端校验。
    #[serde(default = "default_transfer_port")]
    pub transfer_port: u16,
    /// 接收确认档位;缺省 = 收藏自动收,旧数据升级后行为不变。
    #[serde(default = "default_transfer_accept_mode")]
    pub transfer_accept_mode: String,
    /// 接收 PIN;缺省 = 不要 PIN。
    #[serde(default)]
    pub transfer_receive_pin: Option<String>,
    /// 转换对话框记住的设置;None = 旧数据或从没转换过。
    #[serde(default)]
    pub convert_defaults: Option<super::convert_defaults::StoredConvertDefaults>,
    /// 转换对话框里用户存的预设。
    #[serde(default)]
    pub convert_presets: Vec<super::convert_defaults::StoredConvertPreset>,
    /// 超级输入框执行过的输入，带模式前缀，最新的在前。
    #[serde(default)]
    pub super_box_history: Vec<String>,
    /// 超级输入框打开时的模式（`search` / `path`）；None = 旧版本数据。
    #[serde(default)]
    pub super_box_mode: Option<String>,
    /// 多栏视图里回车打开找到的文件时去哪（`expand` / `folder_first` / `open`）；None = 旧版本数据。
    #[serde(default)]
    pub super_box_found_in_columns: Option<String>,
    /// 智能文件夹：存下的 `f:` 写法（词和筛选），侧栏里点开就是这样一次搜索。
    #[serde(default)]
    pub smart_folders: Vec<String>,
    /// 侧栏里各组、组里各项的先后；拖着换过的才记，收藏、智能文件夹的先后就是上面那两串的。
    #[serde(default)]
    pub sidebar_order: bennu_sidebar::SidebarOrder,
    /// 标签清单；None = 还没用过这一版的标签，照界面语言放七种颜色。
    #[serde(default)]
    pub tag_list: Option<bennu_sidebar::TagList>,
    /// 侧栏 LocalSend 下面的设备收着；缺省（旧版本数据）= 展开。
    #[serde(default)]
    pub sidebar_local_send_folded: bool,
    /// 侧栏里收着的几组；缺省（旧版本数据）= 都展开。
    #[serde(default)]
    pub sidebar_folded: bennu_sidebar::FoldedSections,
    /// 双击文件区空白处执行什么（`none`、内置命令或动作的存储名）；None = 旧版本数据。
    #[serde(default)]
    pub blank_double_click: Option<String>,
    #[serde(flatten)]
    pub updates: super::UpdatePreferences,
}

/// 收藏设备条目:fingerprint 是 LocalSend 设备身份(证书指纹)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredFavoriteTransferDevice {
    pub fingerprint: String,
    pub alias: String,
    /// 名字是用户改的;缺省(旧数据)= 跟着对方设备名变。
    #[serde(default)]
    pub custom_alias: bool,
    /// 最后一次见到的 "IP:端口";缺省(旧数据)= 还没找到过。
    #[serde(default)]
    pub address: Option<String>,
    /// 对方自报的设备类型;缺省(旧数据)= 还没见过。
    #[serde(default)]
    pub device_type: Option<String>,
    /// ISO 8601 字符串;仅展示用途,解析失败不参与逻辑。
    #[serde(default)]
    pub added_at: String,
    /// 侧栏里不列它；缺省(旧数据)= 列着。
    #[serde(default)]
    pub hidden_in_sidebar: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredVerifiedTransferDevice {
    pub fingerprint: String,
    pub alias: String,
}

/// 最近一次搜索的范围；目录用 StoredPath 保留非 UTF-8 路径字节。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum StoredLastSearchScope {
    Global,
    Directory { path: StoredPath },
}

/// 一份右键菜单的有序项列表;id 为 app 层定义的稳定字符串。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredContextMenuLayout {
    pub items: Vec<StoredContextMenuItemEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredContextMenuItemEntry {
    pub id: String,
    pub visible: bool,
}

/// 8 份可配置右键菜单的存储形态,字段与 app 层菜单页一一对应。旧版本存过的搜索结果
/// 菜单（`search`）读取时忽略：搜索结果改用文件条目菜单。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredContextMenuLayouts {
    pub file_entry: StoredContextMenuLayout,
    pub file_blank: StoredContextMenuLayout,
    pub trash: StoredContextMenuLayout,
    pub search_entry_types: StoredContextMenuLayout,
    pub list_columns: StoredContextMenuLayout,
    pub sidebar_bookmark: StoredContextMenuLayout,
    pub sidebar_device: StoredContextMenuLayout,
    pub network_connection: StoredContextMenuLayout,
    /// 最上面那排横按钮；没有这一段的是有横按钮以前存的，用默认的。
    #[serde(default)]
    pub buttons: Option<StoredMenuButtons>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredMenuButtons {
    pub file_entry: Vec<String>,
    pub file_blank: Vec<String>,
    pub named: bool,
}

impl Default for StoredUserPreferences {
    fn default() -> Self {
        Self {
            network_list_thumbnail_downloads_enabled: false,
            preview: StoredPreviewPreferences::default(),
            show_hidden_files: false,
            language_setting: default_language_setting(),
            sidebar_width: 180.0,
            info_panel: None,
            folder_tree_limit_to_home: None,
            dock_shows_hovered_item: None,
            right_dock: None,
            right_preview_panel_open: false,
            right_preview_panel_width: None,
            right_preview_preview_ratio: None,
            sidebar_favorites: None,
            network_connections: Vec::new(),
            terminal_emulator: "automatic".to_owned(),
            terminal_shell: None,
            interface_font: None,
            monospace_font: None,
            interface_text_size: None,
            file_operation_verification: "basic_metadata".to_owned(),
            browser_view_mode: "columns".to_owned(),
            icon_grid_size: None,
            columns_view_density: Some(DEFAULT_VIEW_DENSITY_INDEX),
            list_view_density: Some(DEFAULT_VIEW_DENSITY_INDEX),
            icons_view_density: Some(DEFAULT_VIEW_DENSITY_INDEX),
            compact_view_density: Some(DEFAULT_VIEW_DENSITY_INDEX),
            tiles_view_density: Some(DEFAULT_VIEW_DENSITY_INDEX),
            content_view_density: Some(DEFAULT_VIEW_DENSITY_INDEX),
            visible_column_count: default_visible_column_count(),
            startup_location: "home".to_owned(),
            startup_custom_directory: StoredPath::from_path(Path::new("")),
            save_view_state: false,
            shortcuts: Vec::new(),
            shortcut_overrides: Some(Vec::new()),
            letter_keys: default_letter_keys(),
            list_view_columns: default_stored_list_view_columns(),
            list_sort_field: default_list_sort_field(),
            list_sort_direction: default_list_sort_direction(),
            list_directory_size_display_mode: default_list_directory_size_display_mode(),
            file_grouping: None,
            window_controls: default_stored_window_controls(),
            sidebar_style: default_sidebar_style(),
            window_transparency: default_window_transparency(),
            corner_roundness: default_corner_roundness(),
            sidebar_visible: default_sidebar_visible(),
            search_history: Vec::new(),
            last_search_scope: None,
            theme_mode: default_theme_mode(),
            color_scheme: default_color_scheme(),
            accent_color: None,
            hand_pointer_on_controls: None,
            animations: None,
            gpu_acceleration: false,
            gpu_use: None,
            file_icon_style: None,
            launch_window_policy: default_launch_window_policy(),
            column_width_adjust_mode: default_column_width_adjust_mode(),
            context_menu_layouts: None,
            toolbars: None,
            transfer_download_dir: None,
            transfer_device_alias: None,
            transfer_trusted_devices: Vec::new(),
            transfer_verified_devices: Vec::new(),
            transfer_receive_enabled: default_transfer_receive_enabled(),
            transfer_port: default_transfer_port(),
            transfer_accept_mode: default_transfer_accept_mode(),
            transfer_receive_pin: None,
            convert_defaults: None,
            convert_presets: Vec::new(),
            super_box_history: Vec::new(),
            super_box_mode: None,
            super_box_found_in_columns: None,
            smart_folders: Vec::new(),
            sidebar_order: Default::default(),
            tag_list: None,
            sidebar_local_send_folded: false,
            sidebar_folded: Default::default(),
            blank_double_click: None,
            updates: Default::default(),
        }
    }
}

/// 新装/旧数据缺字段的默认策略：每次触发启动都打开新窗口。
fn default_transfer_receive_enabled() -> bool {
    true
}

fn default_transfer_port() -> u16 {
    local_send::DEFAULT_PORT
}

fn default_transfer_accept_mode() -> String {
    super::TransferAcceptMode::AcceptFavorites
        .config_value()
        .to_owned()
}

fn default_launch_window_policy() -> String {
    LAUNCH_WINDOW_POLICY_OPEN_NEW_WINDOW.to_owned()
}

/// 新装/旧数据缺字段的默认策略：保持每栏独立调宽的历史行为。
fn default_column_width_adjust_mode() -> String {
    COLUMN_WIDTH_ADJUST_MODE_PER_COLUMN.to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredWindowControlPlacement {
    pub kind: String,
    pub side: String,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredListViewColumn {
    pub kind: String,
    pub width: f64,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredShortcutBinding {
    pub action_key: String,
    pub binding: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredShortcutOverride {
    pub action_key: String,
    pub keys: Vec<String>,
}

fn default_stored_list_view_columns() -> Vec<StoredListViewColumn> {
    [
        ("name", 320.0, true),
        ("modified", 168.0, true),
        ("size", 96.0, true),
        ("kind", 96.0, true),
        ("owner", 120.0, false),
        ("group", 120.0, false),
        ("permissions", 128.0, false),
        ("accessed", 168.0, false),
        ("created", 168.0, false),
    ]
    .into_iter()
    .map(|(kind, width, visible)| StoredListViewColumn {
        kind: kind.to_owned(),
        width,
        visible,
    })
    .collect()
}

fn default_list_sort_field() -> String {
    "name".to_owned()
}

fn default_list_sort_direction() -> String {
    "ascending".to_owned()
}

fn default_list_directory_size_display_mode() -> String {
    "item_count".to_owned()
}

fn default_theme_mode() -> String {
    "automatic".to_owned()
}

fn default_color_scheme() -> String {
    "default".to_owned()
}

fn default_language_setting() -> String {
    "system".to_owned()
}

fn default_visible_column_count() -> u32 {
    3
}

fn default_sidebar_style() -> String {
    "embedded".to_owned()
}

fn default_window_transparency() -> u8 {
    bennu_theme::window_controls::WindowTransparency::default().percent()
}

fn default_corner_roundness() -> u8 {
    bennu_theme::window_controls::CornerRoundness::default().percent()
}

fn default_sidebar_visible() -> bool {
    true
}

fn default_letter_keys() -> String {
    "type_to_jump".to_owned()
}

fn default_stored_window_controls() -> Vec<StoredWindowControlPlacement> {
    ["minimize", "maximize_restore", "close"]
        .into_iter()
        .map(|kind| StoredWindowControlPlacement {
            kind: kind.to_owned(),
            side: "right".to_owned(),
            visible: true,
        })
        .collect()
}

#[cfg(test)]
#[path = "stored_preferences_tests.rs"]
mod persistence_tests;

#[cfg(test)]
mod tests {
    use bennu_preview::preview_config::StoredPreviewExtensionRules;

    use super::*;

    #[test]
    fn missing_preview_extension_rules_default_to_none() {
        let stored = StoredUserPreferences::default();
        let mut json = serde_json::to_value(&stored).expect("serialize preferences");
        json.as_object_mut()
            .expect("preferences serialize to an object")
            .remove("preview_extension_rules");

        let parsed: StoredUserPreferences =
            serde_json::from_value(json).expect("deserialize preferences");

        assert_eq!(parsed.preview.preview_extension_rules, None);
    }

    #[test]
    fn preview_extension_rules_roundtrip_preserves_empty_lists() {
        let stored = StoredUserPreferences {
            preview: StoredPreviewPreferences {
                preview_extension_rules: Some(StoredPreviewExtensionRules {
                    text: Some(Vec::new()),
                    ..StoredPreviewExtensionRules::default()
                }),
                ..StoredPreviewPreferences::default()
            },
            ..StoredUserPreferences::default()
        };
        let json = serde_json::to_value(&stored).expect("serialize preferences");
        let parsed: StoredUserPreferences =
            serde_json::from_value(json).expect("deserialize preferences");

        let rules = parsed
            .preview
            .preview_extension_rules
            .expect("stored preview rules");
        assert_eq!(rules.text, Some(Vec::new()));
        assert_eq!(rules.image, None);
    }

    #[test]
    fn missing_launch_window_policy_defaults_to_open_new_window() {
        let stored = StoredUserPreferences::default();
        let mut json = serde_json::to_value(&stored).expect("serialize preferences");
        json.as_object_mut()
            .expect("preferences serialize to an object")
            .remove("launch_window_policy");

        let parsed: StoredUserPreferences =
            serde_json::from_value(json).expect("deserialize preferences");

        assert_eq!(
            parsed.launch_window_policy,
            LAUNCH_WINDOW_POLICY_OPEN_NEW_WINDOW
        );
    }

    #[test]
    fn default_launch_window_policy_is_open_new_window() {
        assert_eq!(
            StoredUserPreferences::default().launch_window_policy,
            LAUNCH_WINDOW_POLICY_OPEN_NEW_WINDOW
        );
    }

    #[test]
    fn missing_file_grouping_defaults_to_none_and_roundtrips() {
        // 回归:旧偏好数据没有分组字段,serde 缺省必须回退 None(无分组)。
        let stored = StoredUserPreferences::default();
        let mut json = serde_json::to_value(&stored).expect("serialize preferences");
        json.as_object_mut()
            .expect("preferences serialize to an object")
            .remove("file_grouping");

        let parsed: StoredUserPreferences =
            serde_json::from_value(json).expect("deserialize preferences");

        assert_eq!(parsed.file_grouping, None);

        // 新记录显式落盘分组维度后原样回读。
        let stored = StoredUserPreferences {
            file_grouping: Some("kind".to_owned()),
            ..StoredUserPreferences::default()
        };
        let json = serde_json::to_value(&stored).expect("serialize preferences");
        let parsed: StoredUserPreferences =
            serde_json::from_value(json).expect("deserialize preferences");

        assert_eq!(parsed.file_grouping.as_deref(), Some("kind"));
    }

    #[test]
    fn missing_column_width_adjust_mode_defaults_to_per_column() {
        // 回归:旧偏好数据没有模式字段,必须回退到每栏独立的历史行为。
        let stored = StoredUserPreferences::default();
        let mut json = serde_json::to_value(&stored).expect("serialize preferences");
        json.as_object_mut()
            .expect("preferences serialize to an object")
            .remove("column_width_adjust_mode");

        let parsed: StoredUserPreferences =
            serde_json::from_value(json).expect("deserialize preferences");

        assert_eq!(
            parsed.column_width_adjust_mode,
            COLUMN_WIDTH_ADJUST_MODE_PER_COLUMN
        );
        assert_eq!(
            StoredUserPreferences::default().column_width_adjust_mode,
            COLUMN_WIDTH_ADJUST_MODE_PER_COLUMN
        );
    }

    #[test]
    fn the_old_right_panel_keys_are_read_but_never_written_back() {
        let mut json = serde_json::to_value(StoredUserPreferences::default()).unwrap();
        let object = json.as_object_mut().unwrap();
        assert!(!object.contains_key("right_preview_panel_open"));
        object.remove("right_dock");
        object.insert("right_preview_panel_open".into(), true.into());
        object.insert("right_preview_panel_width".into(), 480.0.into());
        object.insert("right_preview_preview_ratio".into(), 0.8.into());

        let parsed: StoredUserPreferences = serde_json::from_value(json).unwrap();

        assert_eq!(parsed.right_dock, None);
        assert!(parsed.right_preview_panel_open);
        assert_eq!(parsed.right_preview_panel_width, Some(480.0));
        assert_eq!(parsed.right_preview_preview_ratio, Some(0.8));
        let written = serde_json::to_value(&parsed).unwrap();
        assert!(written.get("right_preview_panel_width").is_none());
    }

    #[test]
    fn the_right_dock_roundtrips() {
        let stored = StoredUserPreferences {
            right_dock: Some(StoredRightDock {
                visible: true,
                width: 400.0,
                locked: false,
                groups: vec![StoredDockGroup {
                    panels: vec!["preview".into(), "info".into()],
                    active: 1,
                    portion: 1000,
                }],
            }),
            ..StoredUserPreferences::default()
        };
        let json = serde_json::to_value(&stored).unwrap();
        let parsed: StoredUserPreferences = serde_json::from_value(json).unwrap();
        assert_eq!(parsed.right_dock, stored.right_dock);
    }
}
