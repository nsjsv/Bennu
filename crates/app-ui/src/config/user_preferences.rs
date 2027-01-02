use std::path::PathBuf;

use bennu_preview::preview_config::{StoredPreviewExtensionRules, StoredPreviewPreferences};
use bennu_sidebar::{StoredNetworkConnection, StoredSidebarFavorite};
use bennu_state::{PreferencesChange, StoreResult, StoredPath, UserSettingsStore};
use desktop_linux::TerminalChoice;

use super::app_config::AppConfig;
use super::convert_defaults::{StoredConvertDefaults, StoredConvertPreset};
use super::startup::StartupLocationPolicy;
use super::unrecognized_settings::UnrecognizedSettings;
use super::{
    browser_view_mode_config_value, browser_view_mode_from_config_value, default_user_config,
    list_directory_size_display_mode_config_value,
    list_directory_size_display_mode_from_config_value, normalize_sidebar_width,
    normalize_visible_column_count, sort_direction_config_value, sort_field_config_value,
    transfer_port_from, transfer_receive_pin_from, ColumnWidthAdjustMode, FavoriteTransferDevice,
    LaunchWindowPolicy, PreviewExtensionRules, PreviewFileSizeLimits, SidebarFavoriteConfig,
    StoredLastSearchScope, StoredUserPreferences, TransferAcceptMode, UiLanguageSetting,
    UserConfig, ViewDensityLevel,
};
use crate::app::transfer::VerifiedTransferDevice;
use crate::info_panel::InfoPanelPreferences;
use crate::model::{
    BrowserViewMode, ContextMenuPreferences, FileGroupingMode, LastSearchScope,
    ListDirectorySizeDisplayMode, ListViewPreferences, WindowControlsConfig,
};
use crate::network_connections::SavedNetworkConnection;
use crate::right_dock::RightDockLayout;
use crate::shortcuts::ShortcutConfig;
use bennu_preview::preview_config::{
    media_preview_volume_from_stored, media_preview_volume_percent,
    preview_directory_expand_levels_from_stored, preview_extension_rules_from_stored,
    preview_size_limits_from_stored, MediaEndAction, PreviewAutoClose,
};
use bennu_preview::text_view::TextViewSettings;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::window_controls::{CornerRoundness, SidebarStyle, WindowTransparency};
use bennu_theme::{AccentColor, ColorSchemePreset, ThemeMode};
use bennu_tondo::GpuUse;

use list_view_storage::{list_view_preferences_from_stored, stored_list_view_columns};
use window_control_storage::{stored_window_controls, window_controls_from_stored};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UserPreferences {
    pub(crate) network_list_thumbnail_downloads_enabled: bool,
    pub(crate) preview_size_limits: PreviewFileSizeLimits,
    pub(crate) preview_directory_expand_levels: u8,
    pub(crate) preview_auto_close: PreviewAutoClose,
    pub(crate) preview_extension_rules: PreviewExtensionRules,
    pub(crate) text_preview_view: TextViewSettings,
    pub(crate) media_preview_volume: f32,
    pub(crate) media_end_action: MediaEndAction,
    pub(crate) show_hidden_files: bool,
    pub(crate) language_setting: UiLanguageSetting,
    pub(crate) sidebar_width: f32,
    pub(crate) right_dock: RightDockLayout,
    pub(crate) info_panel: InfoPanelPreferences,
    pub(crate) folder_tree_limit_to_home: bool,
    pub(crate) dock_shows_hovered_item: bool,
    pub(crate) sidebar_favorites: Option<Vec<SidebarFavoriteConfig>>,
    pub(crate) network_connections: Vec<SavedNetworkConnection>,
    pub(crate) terminal_emulator: TerminalChoice,
    pub(crate) terminal_shell: String,
    pub(crate) interface_font: String,
    pub(crate) monospace_font: String,
    pub(crate) interface_text_size: u16,
    pub(crate) browser_view_mode: BrowserViewMode,
    pub(crate) visible_column_count: usize,
    pub(crate) window_controls: WindowControlsConfig,
    pub(crate) sidebar_style: SidebarStyle,
    pub(crate) window_transparency: WindowTransparency,
    pub(crate) corner_roundness: CornerRoundness,
    pub(crate) sidebar_visible: bool,
    pub(crate) columns_view_density: ViewDensityLevel,
    pub(crate) list_view_density: ViewDensityLevel,
    pub(crate) icons_view_density: ViewDensityLevel,
    pub(crate) compact_view_density: ViewDensityLevel,
    pub(crate) tiles_view_density: ViewDensityLevel,
    pub(crate) content_view_density: ViewDensityLevel,
    pub(crate) list_view_preferences: ListViewPreferences,
    pub(crate) list_directory_size_display_mode: ListDirectorySizeDisplayMode,
    pub(crate) file_grouping: FileGroupingMode,
    pub(crate) startup_location_policy: StartupLocationPolicy,
    pub(crate) launch_window_policy: LaunchWindowPolicy,
    pub(crate) column_width_adjust_mode: ColumnWidthAdjustMode,
    pub(crate) blank_double_click: super::BlankDoubleClick,
    pub(crate) startup_custom_directory: PathBuf,
    pub(crate) save_view_state: bool,
    pub(crate) shortcuts: ShortcutConfig,
    pub(crate) letter_mode: crate::shortcuts::LetterMode,
    pub(crate) search_history: crate::model::SearchHistory,
    pub(crate) super_box_history: crate::super_box::SuperBoxHistory,
    pub(crate) super_box_mode: crate::super_box::BoxMode,
    pub(crate) super_box_found_in_columns: crate::super_box::FoundInColumns,
    pub(crate) smart_folders: Vec<String>,
    pub(crate) sidebar_order: bennu_sidebar::SidebarOrder,
    pub(crate) tag_list: bennu_sidebar::TagList,
    pub(crate) sidebar_local_send_folded: bool,
    pub(crate) sidebar_folded: bennu_sidebar::FoldedSections,
    pub(crate) last_search_scope: Option<LastSearchScope>,
    pub(crate) theme_mode: ThemeMode,
    pub(crate) color_scheme: ColorSchemePreset,
    pub(crate) accent_color: AccentColor,
    pub(crate) hand_pointer_on_controls: bool,
    pub(crate) animations: bool,
    pub(crate) gpu_use: GpuUse,
    pub(crate) updates: super::UpdatePreferences,
    pub(crate) file_icon_style: FileIconStyle,
    pub(crate) context_menus: ContextMenuPreferences,
    pub(crate) toolbars: crate::toolbar::ToolbarLayout,
    pub(crate) toolbar_icons: crate::toolbar::ToolbarIcons,
    pub(crate) transfer_download_dir: Option<PathBuf>,
    pub(crate) transfer_device_alias: Option<String>,
    pub(crate) transfer_favorite_devices: Vec<FavoriteTransferDevice>,
    pub(crate) transfer_verified_devices: Vec<VerifiedTransferDevice>,
    pub(crate) transfer_receive_enabled: bool,
    pub(crate) transfer_port: u16,
    pub(crate) transfer_accept_mode: TransferAcceptMode,
    pub(crate) transfer_receive_pin: Option<String>,
    pub(crate) convert_defaults: crate::model::ConvertDefaults,
    pub(crate) convert_presets: Vec<crate::model::ConvertPreset>,
}

impl UserPreferences {
    pub(crate) fn from_user_config(config: &UserConfig) -> Self {
        Self {
            network_list_thumbnail_downloads_enabled: config
                .network_list_thumbnail_downloads_enabled,
            preview_size_limits: config.preview_size_limits,
            preview_directory_expand_levels: config.preview_directory_expand_levels,
            preview_auto_close: config.preview_auto_close,
            preview_extension_rules: config.preview_extension_rules.clone(),
            text_preview_view: config.text_preview_view,
            media_preview_volume: config.media_preview_volume,
            media_end_action: config.media_end_action,
            show_hidden_files: config.show_hidden_files,
            language_setting: config.language_setting,
            sidebar_width: normalize_sidebar_width(config.sidebar_width),
            right_dock: config.right_dock.clone(),
            info_panel: config.info_panel.clone(),
            folder_tree_limit_to_home: config.folder_tree_limit_to_home,
            dock_shows_hovered_item: config.dock_shows_hovered_item,
            sidebar_favorites: config.sidebar_favorites.clone(),
            network_connections: config.network_connections.clone(),
            terminal_emulator: config.terminal_emulator.clone(),
            terminal_shell: config.terminal_shell.clone(),
            interface_font: config.interface_font.clone(),
            monospace_font: config.monospace_font.clone(),
            interface_text_size: config.interface_text_size,
            browser_view_mode: config.browser_view_mode,
            visible_column_count: normalize_visible_column_count(config.visible_column_count),
            window_controls: config.window_controls.clone(),
            sidebar_style: config.sidebar_style,
            window_transparency: config.window_transparency,
            corner_roundness: config.corner_roundness,
            sidebar_visible: config.sidebar_visible,
            columns_view_density: config.columns_view_density,
            list_view_density: config.list_view_density,
            icons_view_density: config.icons_view_density,
            compact_view_density: config.compact_view_density,
            tiles_view_density: config.tiles_view_density,
            content_view_density: config.content_view_density,
            list_view_preferences: config.list_view_preferences.clone(),
            list_directory_size_display_mode: config.list_directory_size_display_mode,
            file_grouping: config.file_grouping,
            startup_location_policy: config.startup_location_policy,
            launch_window_policy: config.launch_window_policy,
            column_width_adjust_mode: config.column_width_adjust_mode,
            blank_double_click: config.blank_double_click.clone(),
            startup_custom_directory: config.startup_custom_directory.clone(),
            save_view_state: config.startup_location_policy.saves_view_state(),
            shortcuts: config.shortcuts.clone(),
            letter_mode: config.letter_mode,
            search_history: config.search_history.clone(),
            super_box_history: config.super_box_history.clone(),
            super_box_mode: config.super_box_mode,
            super_box_found_in_columns: config.super_box_found_in_columns,
            smart_folders: config.smart_folders.clone(),
            sidebar_order: config.sidebar_order.clone(),
            tag_list: config.tag_list.clone(),
            sidebar_local_send_folded: config.sidebar_local_send_folded,
            sidebar_folded: config.sidebar_folded.clone(),
            last_search_scope: config.last_search_scope.clone(),
            theme_mode: config.theme_mode,
            color_scheme: config.color_scheme,
            accent_color: config.accent_color,
            hand_pointer_on_controls: config.hand_pointer_on_controls,
            animations: config.animations,
            gpu_use: config.gpu_use,
            updates: config.updates.clone(),
            file_icon_style: config.file_icon_style,
            context_menus: config.context_menus.clone(),
            toolbars: config.toolbars.clone(),
            toolbar_icons: config.toolbar_icons.clone(),
            transfer_download_dir: config.transfer_download_dir.clone(),
            transfer_device_alias: config.transfer_device_alias.clone(),
            transfer_favorite_devices: config.transfer_favorite_devices.clone(),
            transfer_verified_devices: config.transfer_verified_devices.clone(),
            transfer_receive_enabled: config.transfer_receive_enabled,
            transfer_port: config.transfer_port,
            transfer_accept_mode: config.transfer_accept_mode,
            transfer_receive_pin: config.transfer_receive_pin.clone(),
            convert_defaults: config.convert_defaults.clone(),
            convert_presets: config.convert_presets.clone(),
        }
    }

    pub(crate) fn apply_to_user_config(&self, config: &mut UserConfig) {
        config.network_list_thumbnail_downloads_enabled =
            self.network_list_thumbnail_downloads_enabled;
        config.preview_size_limits = self.preview_size_limits;
        config.preview_directory_expand_levels = self.preview_directory_expand_levels;
        config.preview_auto_close = self.preview_auto_close;
        config.preview_extension_rules = self.preview_extension_rules.clone();
        config.text_preview_view = self.text_preview_view;
        config.media_preview_volume = self.media_preview_volume;
        config.media_end_action = self.media_end_action;
        config.show_hidden_files = self.show_hidden_files;
        config.language_setting = self.language_setting;
        config.sidebar_width = self.sidebar_width;
        config.right_dock = self.right_dock.clone();
        config.info_panel = self.info_panel.clone();
        config.folder_tree_limit_to_home = self.folder_tree_limit_to_home;
        config.dock_shows_hovered_item = self.dock_shows_hovered_item;
        config.sidebar_favorites = self.sidebar_favorites.clone();
        config.network_connections = self.network_connections.clone();
        config.terminal_emulator = self.terminal_emulator.clone();
        config.terminal_shell = self.terminal_shell.clone();
        config.interface_font = self.interface_font.clone();
        config.monospace_font = self.monospace_font.clone();
        config.interface_text_size = self.interface_text_size;
        config.browser_view_mode = self.browser_view_mode;
        config.visible_column_count = normalize_visible_column_count(self.visible_column_count);
        config.window_controls = self.window_controls.clone();
        config.sidebar_style = self.sidebar_style;
        config.window_transparency = self.window_transparency;
        config.corner_roundness = self.corner_roundness;
        config.sidebar_visible = self.sidebar_visible;
        config.columns_view_density = self.columns_view_density;
        config.list_view_density = self.list_view_density;
        config.icons_view_density = self.icons_view_density;
        config.compact_view_density = self.compact_view_density;
        config.tiles_view_density = self.tiles_view_density;
        config.content_view_density = self.content_view_density;
        config.list_view_preferences = self.list_view_preferences.clone();
        config.list_directory_size_display_mode = self.list_directory_size_display_mode;
        config.file_grouping = self.file_grouping;
        config.startup_location_policy = self.startup_location_policy;
        config.launch_window_policy = self.launch_window_policy;
        config.column_width_adjust_mode = self.column_width_adjust_mode;
        config.blank_double_click = self.blank_double_click.clone();
        config.startup_custom_directory = self.startup_custom_directory.clone();
        config.save_view_state = self.startup_location_policy.saves_view_state();
        config.shortcuts = self.shortcuts.clone();
        config.letter_mode = self.letter_mode;
        config.search_history = self.search_history.clone();
        config.super_box_history = self.super_box_history.clone();
        config.super_box_mode = self.super_box_mode;
        config.super_box_found_in_columns = self.super_box_found_in_columns;
        config.smart_folders = self.smart_folders.clone();
        config.sidebar_order = self.sidebar_order.clone();
        config.tag_list = self.tag_list.clone();
        config.sidebar_local_send_folded = self.sidebar_local_send_folded;
        config.sidebar_folded = self.sidebar_folded.clone();
        config.last_search_scope = self.last_search_scope.clone();
        config.theme_mode = self.theme_mode;
        config.color_scheme = self.color_scheme;
        config.accent_color = self.accent_color;
        config.hand_pointer_on_controls = self.hand_pointer_on_controls;
        config.animations = self.animations;
        config.gpu_use = self.gpu_use;
        config.updates = self.updates.clone();
        config.file_icon_style = self.file_icon_style;
        config.context_menus = self.context_menus.clone();
        config.toolbars = self.toolbars.clone();
        config.toolbar_icons = self.toolbar_icons.clone();
        config.transfer_download_dir = self.transfer_download_dir.clone();
        config.transfer_device_alias = self.transfer_device_alias.clone();
        config.transfer_favorite_devices = self.transfer_favorite_devices.clone();
        config.transfer_verified_devices = self.transfer_verified_devices.clone();
        config.transfer_receive_enabled = self.transfer_receive_enabled;
        config.transfer_port = self.transfer_port;
        config.transfer_accept_mode = self.transfer_accept_mode;
        config.transfer_receive_pin = self.transfer_receive_pin.clone();
        config.convert_defaults = self.convert_defaults.clone();
        config.convert_presets = self.convert_presets.clone();
    }

    pub(crate) fn to_stored(&self) -> StoredUserPreferences {
        let mut stored = StoredUserPreferences::default();
        stored.network_list_thumbnail_downloads_enabled =
            self.network_list_thumbnail_downloads_enabled;
        // 新代码写分类型键，legacy 全局键写 None（只读迁移，见
        // bennu-preview::preview_config 的迁移语义）。
        stored.preview = StoredPreviewPreferences {
            max_preview_file_bytes: None,
            preview_text_size_bytes: None,
            preview_image_size_bytes: Some(self.preview_size_limits.image_bytes),
            preview_video_size_bytes: None,
            preview_audio_size_bytes: None,
            preview_archive_size_bytes: None,
            preview_document_size_bytes: Some(self.preview_size_limits.document_bytes),
            preview_sqlite_size_bytes: Some(self.preview_size_limits.sqlite_bytes),
            preview_extension_rules: Some(StoredPreviewExtensionRules {
                text: None,
                image: None,
                video: None,
                audio: None,
                sqlite: Some(self.preview_extension_rules.sqlite.clone()),
                archive: Some(self.preview_extension_rules.archive.clone()),
                document: Some(self.preview_extension_rules.document.clone()),
            }),
            preview_directory_expand_levels: Some(self.preview_directory_expand_levels),
            preview_extra_text_extensions: Some(self.preview_extension_rules.text.clone()),
            text_preview_zoom_percent: Some(self.text_preview_view.zoom_percent),
            text_preview_wrap: Some(self.text_preview_view.wrap),
            preview_extra_audio_extensions: Some(self.preview_extension_rules.audio.clone()),
            media_preview_volume_percent: Some(media_preview_volume_percent(
                self.media_preview_volume,
            )),
            audio_end_action: Some(self.media_end_action.stored_name().to_owned()),
            preview_extra_video_extensions: Some(self.preview_extension_rules.video.clone()),
            preview_extra_image_extensions: Some(self.preview_extension_rules.image.clone()),
            preview_closes_on_focus_loss: Some(self.preview_auto_close.on_focus_loss),
            preview_closes_on_file_switch: Some(self.preview_auto_close.on_file_switch),
        };
        stored.show_hidden_files = self.show_hidden_files;
        stored.language_setting = self.language_setting.config_value().to_owned();
        stored.sidebar_width = f64::from(normalize_sidebar_width(self.sidebar_width));
        stored.right_dock = Some(right_dock_to_stored(&self.right_dock));
        stored.info_panel = Some(info_panel_to_stored(&self.info_panel));
        stored.folder_tree_limit_to_home = Some(self.folder_tree_limit_to_home);
        stored.dock_shows_hovered_item = Some(self.dock_shows_hovered_item);
        stored.sidebar_favorites = self
            .sidebar_favorites
            .as_ref()
            .map(|favorites| stored_sidebar_favorites(favorites));
        stored.network_connections = stored_network_connections(&self.network_connections);
        stored.terminal_emulator = self.terminal_emulator.config_value().to_owned();
        stored.terminal_shell = Some(self.terminal_shell.clone());
        stored.interface_font = Some(self.interface_font.clone());
        stored.monospace_font = Some(self.monospace_font.clone());
        stored.interface_text_size = Some(self.interface_text_size);
        stored.browser_view_mode =
            browser_view_mode_config_value(self.browser_view_mode).to_owned();
        stored.visible_column_count =
            normalize_visible_column_count(self.visible_column_count) as u32;
        stored.window_controls = stored_window_controls(&self.window_controls);
        stored.sidebar_style = self.sidebar_style.config_value().to_owned();
        stored.window_transparency = self.window_transparency.percent();
        stored.corner_roundness = self.corner_roundness.percent();
        stored.sidebar_visible = self.sidebar_visible;
        stored.columns_view_density = Some(self.columns_view_density.index());
        stored.list_view_density = Some(self.list_view_density.index());
        stored.icons_view_density = Some(self.icons_view_density.index());
        stored.compact_view_density = Some(self.compact_view_density.index());
        stored.tiles_view_density = Some(self.tiles_view_density.index());
        stored.content_view_density = Some(self.content_view_density.index());
        stored.list_view_columns = stored_list_view_columns(&self.list_view_preferences);
        stored.list_sort_field =
            sort_field_config_value(self.list_view_preferences.sort().field).to_owned();
        stored.list_sort_direction =
            sort_direction_config_value(self.list_view_preferences.sort().direction).to_owned();
        stored.list_directory_size_display_mode =
            list_directory_size_display_mode_config_value(self.list_directory_size_display_mode)
                .to_owned();
        stored.file_grouping = Some(self.file_grouping.config_value().to_owned());
        stored.startup_location = self.startup_location_policy.config_value().to_owned();
        stored.launch_window_policy = self.launch_window_policy.config_value().to_owned();
        stored.column_width_adjust_mode = self.column_width_adjust_mode.config_value().to_owned();
        stored.blank_double_click = Some(self.blank_double_click.config_value());
        stored.startup_custom_directory = StoredPath::from_path(&self.startup_custom_directory);
        stored.save_view_state = self.startup_location_policy.saves_view_state();
        stored.shortcut_overrides = Some(stored_shortcut_overrides(&self.shortcuts));
        stored.letter_keys = self.letter_mode.config_value().to_owned();
        stored.search_history = self.search_history.entries().to_vec();
        stored.super_box_history = self.super_box_history.entries().to_vec();
        stored.super_box_mode = Some(self.super_box_mode.config_value().to_owned());
        stored.super_box_found_in_columns =
            Some(self.super_box_found_in_columns.config_value().to_owned());
        stored.smart_folders = self.smart_folders.clone();
        stored.sidebar_order = self.sidebar_order.clone();
        stored.tag_list = Some(self.tag_list.clone());
        stored.sidebar_local_send_folded = self.sidebar_local_send_folded;
        stored.sidebar_folded = self.sidebar_folded.clone();
        stored.last_search_scope = self.last_search_scope.as_ref().map(|scope| match scope {
            LastSearchScope::Global => StoredLastSearchScope::Global,
            LastSearchScope::Directory(path) => StoredLastSearchScope::Directory {
                path: StoredPath::from_path(path),
            },
        });
        stored.theme_mode = self.theme_mode.config_value().to_owned();
        stored.color_scheme = self.color_scheme.config_value().to_owned();
        stored.accent_color = Some(self.accent_color.config_value().to_owned());
        stored.hand_pointer_on_controls = Some(self.hand_pointer_on_controls);
        stored.animations = Some(self.animations);
        stored.gpu_use = Some(self.gpu_use.config_value().to_owned());
        stored.updates = self.updates.clone();
        stored.file_icon_style = Some(self.file_icon_style.config_value().to_owned());
        stored.context_menu_layouts = Some(stored_context_menu_layouts(&self.context_menus));
        stored.toolbars = stored_toolbars(&self.toolbars, &self.toolbar_icons);
        stored.transfer_download_dir = self
            .transfer_download_dir
            .as_ref()
            .map(|dir| StoredPath::from_path(dir));
        stored.transfer_device_alias = self.transfer_device_alias.clone();
        stored.transfer_trusted_devices =
            stored_favorite_transfer_devices(&self.transfer_favorite_devices);
        stored.transfer_verified_devices =
            stored_verified_transfer_devices(&self.transfer_verified_devices);
        stored.transfer_receive_enabled = self.transfer_receive_enabled;
        stored.transfer_port = self.transfer_port;
        stored.transfer_accept_mode = self.transfer_accept_mode.config_value().to_owned();
        stored.transfer_receive_pin = self.transfer_receive_pin.clone();
        stored.convert_defaults =
            Some(StoredConvertDefaults::from_defaults(&self.convert_defaults));
        stored.convert_presets = self
            .convert_presets
            .iter()
            .map(StoredConvertPreset::from_preset)
            .collect();
        stored
    }

    /// 把存储值转成界面设置；值不认识的项换成默认值，并在结果里列出这些项。
    pub(crate) fn from_stored(
        stored: StoredUserPreferences,
        default: &UserConfig,
    ) -> InterpretedPreferences {
        let default_preferences = Self::from_user_config(default);
        let mut unrecognized = UnrecognizedSettings::default();
        let stored_theme_mode = ThemeMode::from_config_value(&stored.theme_mode);
        let stored_color_scheme = ColorSchemePreset::from_stored_value(&stored.color_scheme);
        // 主题模式与配色要么一起用、要么一起回落：只认一半会拼出用户没选过的组合。
        if stored_theme_mode.is_none() {
            unrecognized.note("theme_mode");
        }
        if stored_color_scheme.is_none() {
            unrecognized.note("color_scheme");
        }
        let (theme_mode, color_scheme) = match (stored_theme_mode, stored_color_scheme) {
            (Some(theme_mode), Some(color_scheme)) => (theme_mode, color_scheme),
            _ => (
                default_preferences.theme_mode,
                default_preferences.color_scheme,
            ),
        };
        let accent_color = match &stored.accent_color {
            Some(stored) => unrecognized.value_or_default(
                "accent_color",
                AccentColor::from_config_value(stored),
                default_preferences.accent_color,
            ),
            None => default_preferences.accent_color,
        };
        let startup_location_policy = unrecognized.value_or_default(
            "startup_location",
            StartupLocationPolicy::from_config_value(&stored.startup_location),
            default_preferences.startup_location_policy,
        );
        let list_view_preferences =
            list_view_preferences_from_stored(&stored, &default_preferences, &mut unrecognized);
        let window_controls =
            window_controls_from_stored(&stored, &default_preferences, &mut unrecognized);
        let sidebar_style = unrecognized.value_or_default(
            "sidebar_style",
            SidebarStyle::from_config_value(&stored.sidebar_style),
            default_preferences.sidebar_style,
        );
        let window_transparency = unrecognized.value_or_default(
            "window_transparency",
            WindowTransparency::from_percent(stored.window_transparency),
            default_preferences.window_transparency,
        );
        let corner_roundness = unrecognized.value_or_default(
            "corner_roundness",
            CornerRoundness::from_percent(stored.corner_roundness),
            default_preferences.corner_roundness,
        );
        let context_menus =
            context_menu_preferences_from_stored(&stored, &default_preferences, &mut unrecognized);
        let (toolbars, toolbar_icons) =
            toolbars_from_stored(&stored, &default_preferences, &mut unrecognized);
        let columns_view_density = stored
            .columns_view_density
            .map(ViewDensityLevel::from_index)
            .unwrap_or(default_preferences.columns_view_density);
        let list_view_density = stored
            .list_view_density
            .map(ViewDensityLevel::from_index)
            .unwrap_or(default_preferences.list_view_density);
        let icons_view_density = stored
            .icons_view_density
            .map(ViewDensityLevel::from_index)
            .or_else(|| {
                stored
                    .icon_grid_size
                    .map(ViewDensityLevel::from_icon_grid_size)
            })
            .unwrap_or(default_preferences.icons_view_density);
        let compact_view_density = stored
            .compact_view_density
            .map(ViewDensityLevel::from_index)
            .unwrap_or(default_preferences.compact_view_density);
        let tiles_view_density = stored
            .tiles_view_density
            .map(ViewDensityLevel::from_index)
            .unwrap_or(default_preferences.tiles_view_density);
        let content_view_density = stored
            .content_view_density
            .map(ViewDensityLevel::from_index)
            .unwrap_or(default_preferences.content_view_density);
        // None = 旧版本数据未持久化过分组设置，不算读不懂；有值但不认识才算。
        let file_grouping = match stored.file_grouping.as_deref() {
            Some(value) => unrecognized.value_or_default(
                "file_grouping",
                FileGroupingMode::from_config_value(value),
                default_preferences.file_grouping,
            ),
            None => default_preferences.file_grouping,
        };
        let shortcuts = shortcut_config_from_stored(&stored, &mut unrecognized);
        let language_setting = unrecognized.value_or_default(
            "language_setting",
            UiLanguageSetting::from_config_value(&stored.language_setting),
            default_preferences.language_setting,
        );
        let mut sidebar_order = stored.sidebar_order.clone();
        let tag_list = stored
            .tag_list
            .clone()
            .unwrap_or_else(|| crate::config::first_tag_list(language_setting, &mut sidebar_order));
        let preferences = Self {
            network_list_thumbnail_downloads_enabled: stored
                .network_list_thumbnail_downloads_enabled,
            preview_size_limits: preview_size_limits_from_stored(
                &stored.preview,
                default_preferences.preview_size_limits,
            ),
            preview_directory_expand_levels: preview_directory_expand_levels_from_stored(
                &stored.preview,
                default_preferences.preview_directory_expand_levels,
            ),
            preview_auto_close: PreviewAutoClose::from_stored(&stored.preview),
            text_preview_view: TextViewSettings::from_stored(
                stored.preview.text_preview_zoom_percent,
                stored.preview.text_preview_wrap,
            ),
            media_preview_volume: media_preview_volume_from_stored(
                stored.preview.media_preview_volume_percent,
            ),
            media_end_action: MediaEndAction::from_stored(
                stored.preview.audio_end_action.as_deref(),
            ),
            preview_extension_rules: preview_extension_rules_from_stored(
                &stored.preview,
                &default_preferences.preview_extension_rules,
            ),
            show_hidden_files: stored.show_hidden_files,
            language_setting,
            sidebar_width: normalize_sidebar_width(stored.sidebar_width as f32),
            right_dock: right_dock_from_stored(&stored, &mut unrecognized),
            info_panel: info_panel_from_stored(&stored, &default_preferences, &mut unrecognized),
            folder_tree_limit_to_home: stored
                .folder_tree_limit_to_home
                .unwrap_or(default_preferences.folder_tree_limit_to_home),
            dock_shows_hovered_item: stored
                .dock_shows_hovered_item
                .unwrap_or(default_preferences.dock_shows_hovered_item),
            sidebar_favorites: stored
                .sidebar_favorites
                .map(|favorites| bennu_sidebar::sidebar_favorites_from_stored(&favorites)),
            network_connections: network_connections_from_stored(
                &stored.network_connections,
                &mut unrecognized,
            ),
            terminal_emulator: unrecognized.value_or_default(
                "terminal_emulator",
                TerminalChoice::from_config_value(&stored.terminal_emulator),
                default_preferences.terminal_emulator,
            ),
            terminal_shell: stored
                .terminal_shell
                .clone()
                .unwrap_or(default_preferences.terminal_shell.clone()),
            interface_font: stored
                .interface_font
                .clone()
                .unwrap_or(default_preferences.interface_font.clone()),
            monospace_font: stored
                .monospace_font
                .clone()
                .unwrap_or(default_preferences.monospace_font.clone()),
            interface_text_size: stored.interface_text_size.map_or(
                default_preferences.interface_text_size,
                bennu_theme::typography::nearest_text_size,
            ),
            browser_view_mode: unrecognized.value_or_default(
                "browser_view_mode",
                browser_view_mode_from_config_value(&stored.browser_view_mode),
                default_preferences.browser_view_mode,
            ),
            visible_column_count: normalize_visible_column_count(
                stored.visible_column_count as usize,
            ),
            window_controls,
            sidebar_style,
            window_transparency,
            corner_roundness,
            sidebar_visible: stored.sidebar_visible,
            columns_view_density,
            list_view_density,
            icons_view_density,
            compact_view_density,
            tiles_view_density,
            content_view_density,
            list_view_preferences,
            list_directory_size_display_mode: unrecognized.value_or_default(
                "list_directory_size_display_mode",
                list_directory_size_display_mode_from_config_value(
                    &stored.list_directory_size_display_mode,
                ),
                default_preferences.list_directory_size_display_mode,
            ),
            file_grouping,
            startup_location_policy,
            launch_window_policy: unrecognized.value_or_default(
                "launch_window_policy",
                LaunchWindowPolicy::from_config_value(&stored.launch_window_policy),
                default_preferences.launch_window_policy,
            ),
            column_width_adjust_mode: unrecognized.value_or_default(
                "column_width_adjust_mode",
                ColumnWidthAdjustMode::from_config_value(&stored.column_width_adjust_mode),
                default_preferences.column_width_adjust_mode,
            ),
            // None = 旧版本数据，用默认值。
            blank_double_click: match stored.blank_double_click.as_deref() {
                None => default_preferences.blank_double_click.clone(),
                Some(value) => unrecognized.value_or_default(
                    "blank_double_click",
                    super::BlankDoubleClick::from_config_value(value),
                    default_preferences.blank_double_click.clone(),
                ),
            },
            startup_custom_directory: stored.startup_custom_directory.to_path_buf(),
            save_view_state: startup_location_policy.saves_view_state(),
            shortcuts,
            letter_mode: unrecognized.value_or_default(
                "letter_keys",
                crate::shortcuts::LetterMode::from_config_value(&stored.letter_keys),
                default_preferences.letter_mode,
            ),
            search_history: crate::model::SearchHistory::from_persisted(
                stored.search_history.clone(),
            ),
            super_box_history: crate::super_box::SuperBoxHistory::from_persisted(
                stored.super_box_history.clone(),
            ),
            smart_folders: stored.smart_folders.clone(),
            sidebar_order,
            tag_list,
            sidebar_local_send_folded: stored.sidebar_local_send_folded,
            sidebar_folded: stored.sidebar_folded.clone(),
            // None = 旧版本数据，用默认值。
            super_box_found_in_columns: match stored.super_box_found_in_columns.as_deref() {
                None => default_preferences.super_box_found_in_columns,
                Some(value) => unrecognized.value_or_default(
                    "super_box_found_in_columns",
                    crate::super_box::FoundInColumns::from_config_value(value),
                    default_preferences.super_box_found_in_columns,
                ),
            },
            // None = 旧版本数据，用默认的搜索。
            super_box_mode: match stored.super_box_mode.as_deref() {
                None => default_preferences.super_box_mode,
                Some(value) => unrecognized.value_or_default(
                    "super_box_mode",
                    crate::super_box::BoxMode::from_config_value(value),
                    default_preferences.super_box_mode,
                ),
            },
            last_search_scope: stored.last_search_scope.as_ref().map(|scope| match scope {
                StoredLastSearchScope::Global => LastSearchScope::Global,
                StoredLastSearchScope::Directory { path } => {
                    LastSearchScope::Directory(path.to_path_buf())
                }
            }),
            theme_mode,
            color_scheme,
            accent_color,
            hand_pointer_on_controls: stored
                .hand_pointer_on_controls
                .unwrap_or(default_preferences.hand_pointer_on_controls),
            animations: stored.animations.unwrap_or(default_preferences.animations),
            gpu_use: unrecognized.value_or_default(
                "gpu_use",
                GpuUse::from_stored(stored.gpu_use.as_deref(), stored.gpu_acceleration),
                default_preferences.gpu_use,
            ),
            updates: stored.updates.clone(),
            // None = 旧版本数据，用默认的彩色图标。
            file_icon_style: match stored.file_icon_style.as_deref() {
                None => default_preferences.file_icon_style,
                Some(value) => unrecognized.value_or_default(
                    "file_icon_style",
                    FileIconStyle::from_config_value(value),
                    default_preferences.file_icon_style,
                ),
            },
            context_menus,
            toolbars,
            toolbar_icons,
            transfer_download_dir: stored
                .transfer_download_dir
                .as_ref()
                .map(|dir| dir.to_path_buf()),
            transfer_device_alias: stored.transfer_device_alias.clone(),
            transfer_favorite_devices: favorite_transfer_devices_from_stored(
                &stored.transfer_trusted_devices,
                &mut unrecognized,
            ),
            transfer_verified_devices: verified_transfer_devices_from_stored(
                &stored.transfer_verified_devices,
                &mut unrecognized,
            ),
            transfer_receive_enabled: stored.transfer_receive_enabled,
            transfer_port: unrecognized.value_or_default(
                "transfer_port",
                transfer_port_from(stored.transfer_port),
                default_preferences.transfer_port,
            ),
            transfer_accept_mode: unrecognized.value_or_default(
                "transfer_accept_mode",
                TransferAcceptMode::from_config_value(&stored.transfer_accept_mode),
                default_preferences.transfer_accept_mode,
            ),
            transfer_receive_pin: stored.transfer_receive_pin.as_deref().and_then(|pin| {
                let recognized = transfer_receive_pin_from(pin);
                if recognized.is_none() {
                    unrecognized.note("transfer_receive_pin");
                }
                recognized
            }),
            convert_defaults: stored.convert_defaults.as_ref().map_or_else(
                || default_preferences.convert_defaults.clone(),
                |stored| stored.to_defaults(&mut unrecognized),
            ),
            convert_presets: stored
                .convert_presets
                .iter()
                .map(|preset| preset.to_preset(&mut unrecognized))
                .collect(),
        };
        InterpretedPreferences {
            preferences,
            unrecognized,
        }
    }
}

/// `from_stored` 的结果：界面设置，以及值不认识、已换成默认值的项。
#[derive(Debug)]
pub(crate) struct InterpretedPreferences {
    pub(crate) preferences: UserPreferences,
    pub(crate) unrecognized: UnrecognizedSettings,
}

impl Default for UserPreferences {
    fn default() -> Self {
        Self::from_user_config(&default_user_config())
    }
}

impl UserConfig {
    pub(crate) fn from_parts(app_config: AppConfig, preferences: UserPreferences) -> Self {
        let mut config = default_user_config();
        app_config.apply_to_user_config(&mut config);
        preferences.apply_to_user_config(&mut config);
        config
    }

    pub(crate) fn user_preferences(&self) -> UserPreferences {
        UserPreferences::from_user_config(self)
    }
}

pub(crate) fn save_user_preferences(
    store: &UserSettingsStore,
    change: &PreferencesChange<UserPreferences>,
) -> StoreResult<()> {
    store.save_user_preferences(&stored_change(change))
}

pub(crate) fn stored_change(
    change: &PreferencesChange<UserPreferences>,
) -> PreferencesChange<StoredUserPreferences> {
    PreferencesChange {
        seen: change.seen.to_stored(),
        current: change.current.to_stored(),
    }
}

fn stored_sidebar_favorites(favorites: &[SidebarFavoriteConfig]) -> Vec<StoredSidebarFavorite> {
    favorites
        .iter()
        .map(|favorite| StoredSidebarFavorite {
            label: favorite.label.clone(),
            path: StoredPath::from_path(&favorite.path),
        })
        .collect()
}

fn stored_network_connections(
    connections: &[SavedNetworkConnection],
) -> Vec<StoredNetworkConnection> {
    connections
        .iter()
        .map(|saved| StoredNetworkConnection {
            id: saved.connection.id.as_str().to_owned(),
            label: saved.connection.label.clone(),
            protocol: saved.connection.protocol.config_value().to_owned(),
            uri: saved.connection.uri.clone(),
            auto_connect: saved.auto_connect,
        })
        .collect()
}

/// 解释与文件选择器共用（`bennu_sidebar`）；这里另记被丢弃的条目，供设置损坏提示。
fn network_connections_from_stored(
    connections: &[StoredNetworkConnection],
    unrecognized: &mut UnrecognizedSettings,
) -> Vec<SavedNetworkConnection> {
    let restored = bennu_sidebar::network_connections_from_stored(connections);
    unrecognized.note_dropped("network_connections", connections.len(), restored.len());
    restored
}

mod context_menu_storage;
mod list_view_storage;
mod window_control_storage;
use context_menu_storage::{context_menu_preferences_from_stored, stored_context_menu_layouts};
mod shortcut_storage;
mod toolbar_storage;
use shortcut_storage::{shortcut_config_from_stored, stored_shortcut_overrides};
use toolbar_storage::{stored_toolbars, toolbars_from_stored};
mod right_dock_storage;
use right_dock_storage::{
    info_panel_from_stored, info_panel_to_stored, right_dock_from_stored, right_dock_to_stored,
};
mod transfer_favorites;
use transfer_favorites::{
    favorite_transfer_devices_from_stored, stored_favorite_transfer_devices,
    stored_verified_transfer_devices, verified_transfer_devices_from_stored,
};

#[cfg(test)]
mod tests;
