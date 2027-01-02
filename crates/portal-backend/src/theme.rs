//! FileChooser 窗口的外观解析：配色、侧栏样式、窗口按钮。与主程序走同一条构造链路
//! （`bennu_theme::ApplicationTheme::active`），保证两种进程呈现同一套配色：
//! 外观偏好从主程序的状态库读，Matugen 仅在选中时读，系统深浅色由
//! daemon 订阅系统设置后传进来。portal 进程常驻，每次开窗和系统设置变化时都重新
//! 解析，否则会锁死在登录时刻。

use std::path::Path;

use bennu_state::UserSettingsStore;
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::window_controls::{
    CornerRoundness, SidebarStyle, WindowControlKind, WindowControlPlacement, WindowControlSide,
    WindowControlsConfig, WindowTransparency,
};
use bennu_theme::{
    parse_matugen_colors, AccentColor, ApplicationTheme, ColorSchemePreset, MatugenColors,
    SystemLook, ThemeMode, UiColorRoles,
};
use bennu_tondo::theme::clickable_pointer;
use bennu_tondo::GpuUse;
use serde::{Deserialize, Serialize};
use tondo_ui::PointerShape;

/// 从主程序状态库读出的外观偏好（解析失败视为未设置）。
pub(crate) struct StoredAppearance {
    pub(crate) theme_mode: ThemeMode,
    pub(crate) color_scheme: ColorSchemePreset,
    pub(crate) accent_color: AccentColor,
    pub(crate) sidebar_style: SidebarStyle,
    pub(crate) window_transparency: WindowTransparency,
    pub(crate) corner_roundness: CornerRoundness,
    pub(crate) gpu_use: GpuUse,
    pub(crate) window_controls: WindowControlsConfig,
    pub(crate) file_icon_style: FileIconStyle,
    pub(crate) hand_pointer_on_controls: bool,
    pub(crate) animations: bool,
}

/// 选择窗、预览窗画出来的样子：一次读设置得到的配色、侧栏样式、窗口按钮（放哪边、
/// 藏哪个）、可点控件的指针形状、文件图标（彩色还是单色）和要不要动画，和主程序的窗口一样。
pub(crate) struct PickerLook {
    pub(crate) theme: UiColorRoles,
    /// 选的哪套配色：Tondo 外壳照它把配色铺成 Tondo 的明暗层次。
    pub(crate) color_scheme: ColorSchemePreset,
    pub(crate) accent_color: AccentColor,
    pub(crate) sidebar_style: SidebarStyle,
    pub(crate) window_transparency: WindowTransparency,
    pub(crate) corner_roundness: CornerRoundness,
    pub(crate) gpu_use: GpuUse,
    pub(crate) window_controls: WindowControlsConfig,
    pub(crate) file_icon_style: FileIconStyle,
    pub(crate) clickable_pointer: PointerShape,
    pub(crate) animations: bool,
}

pub(crate) fn resolve_look(system: SystemLook) -> PickerLook {
    let appearance = read_stored_appearance(&state_database_path());
    // Matugen 文件只在显式选中时读；默认和出名配色绝不会被生成文件换色。
    let matugen = appearance
        .as_ref()
        .filter(|appearance| appearance.color_scheme == ColorSchemePreset::Matugen)
        .and_then(|_| load_matugen_colors());
    let theme = compose(system, appearance.as_ref(), matugen);
    match appearance {
        Some(appearance) => PickerLook {
            theme,
            color_scheme: appearance.color_scheme,
            accent_color: appearance.accent_color,
            sidebar_style: appearance.sidebar_style,
            window_transparency: appearance.window_transparency,
            corner_roundness: appearance.corner_roundness,
            gpu_use: appearance.gpu_use,
            window_controls: appearance.window_controls,
            file_icon_style: appearance.file_icon_style,
            clickable_pointer: clickable_pointer(appearance.hand_pointer_on_controls),
            animations: appearance.animations,
        },
        None => PickerLook {
            theme,
            color_scheme: ColorSchemePreset::Default,
            accent_color: AccentColor::default(),
            sidebar_style: SidebarStyle::default(),
            window_transparency: WindowTransparency::default(),
            corner_roundness: CornerRoundness::default(),
            gpu_use: GpuUse::default(),
            window_controls: WindowControlsConfig::default(),
            file_icon_style: FileIconStyle::default(),
            clickable_pointer: clickable_pointer(false),
            animations: true,
        },
    }
}

/// 状态库缺失/损坏 = 未设置：跟随系统深浅 + 默认配色。
fn compose(
    system: SystemLook,
    appearance: Option<&StoredAppearance>,
    matugen: Option<MatugenColors>,
) -> UiColorRoles {
    let mut theme = ApplicationTheme::new(system);
    theme.replace_matugen(matugen);
    match appearance {
        Some(appearance) => theme.active(
            appearance.theme_mode,
            appearance.color_scheme,
            appearance.accent_color,
        ),
        None => theme.active(
            ThemeMode::Automatic,
            ColorSchemePreset::Default,
            AccentColor::Scheme,
        ),
    }
}

pub(crate) fn state_database_path() -> std::path::PathBuf {
    // 与主程序 config::default_state_database_path 同一个文件。
    file_core::app_dirs::app_data_dir().join("state.sqlite")
}

/// 设置文档里外观用到的键，缺省值与主程序的设置文档一致（旧数据没有这些键）。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct AppearanceSettings {
    #[serde(default = "default_theme_mode")]
    theme_mode: String,
    #[serde(default = "default_color_scheme")]
    color_scheme: String,
    #[serde(default)]
    accent_color: Option<String>,
    #[serde(default = "default_sidebar_style")]
    sidebar_style: String,
    #[serde(default = "default_window_transparency")]
    window_transparency: u8,
    #[serde(default = "default_corner_roundness")]
    corner_roundness: u8,
    #[serde(default)]
    gpu_acceleration: bool,
    #[serde(default)]
    gpu_use: Option<String>,
    #[serde(default = "default_window_controls")]
    window_controls: Vec<StoredWindowControl>,
    /// 主程序存的是 `Option<bool>`：没改过是 null，旧数据没有这个键。
    #[serde(default)]
    hand_pointer_on_controls: Option<bool>,
    /// 同上：没改过、旧数据都是开。
    #[serde(default)]
    animations: Option<bool>,
    /// 主程序存的也是 `Option<String>`：没改过是 null，旧数据没有这个键。
    #[serde(default)]
    file_icon_style: Option<String>,
}

/// 主程序设置文档里一个窗口按钮的写法。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredWindowControl {
    kind: String,
    side: String,
    visible: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme_mode: default_theme_mode(),
            color_scheme: default_color_scheme(),
            accent_color: None,
            sidebar_style: default_sidebar_style(),
            window_transparency: default_window_transparency(),
            corner_roundness: default_corner_roundness(),
            gpu_acceleration: false,
            gpu_use: None,
            window_controls: default_window_controls(),
            hand_pointer_on_controls: None,
            animations: None,
            file_icon_style: None,
        }
    }
}

fn default_window_controls() -> Vec<StoredWindowControl> {
    WindowControlsConfig::default()
        .placements()
        .iter()
        .map(|placement| StoredWindowControl {
            kind: placement.kind().config_value().to_owned(),
            side: placement.side().config_value().to_owned(),
            visible: placement.visibility().is_visible(),
        })
        .collect()
}

/// 认不出的按钮丢掉、认不出的边放回默认那边；缺的按钮由 `from_partial_placements` 补成默认。
/// 规则和主程序读设置时一样，只是这里只读不提示（主程序启动时会提示并改回）。
fn window_controls_from_stored(stored: &[StoredWindowControl]) -> WindowControlsConfig {
    let defaults = WindowControlsConfig::default();
    WindowControlsConfig::from_partial_placements(
        stored
            .iter()
            .filter_map(|placement| {
                let kind = WindowControlKind::from_config_value(&placement.kind)?;
                let side = WindowControlSide::from_config_value(&placement.side)
                    .unwrap_or_else(|| defaults.placement(kind).side());
                Some(WindowControlPlacement::new(
                    kind,
                    side,
                    placement.visible.into(),
                ))
            })
            .collect(),
    )
}

fn default_sidebar_style() -> String {
    SidebarStyle::default().config_value().to_owned()
}

fn default_window_transparency() -> u8 {
    WindowTransparency::default().percent()
}

fn default_corner_roundness() -> u8 {
    CornerRoundness::default().percent()
}

fn default_theme_mode() -> String {
    "automatic".to_owned()
}

fn default_color_scheme() -> String {
    "default".to_owned()
}

/// 只读：读不懂的项已由存储层换成默认值；读出错时记日志、按未设置处理，不备份、不写
/// （主程序启动时会备份并提示）。
fn read_stored_appearance(db_path: &Path) -> Option<StoredAppearance> {
    let read = UserSettingsStore::new(db_path)
        .and_then(|store| store.read_user_preferences(&AppearanceSettings::default()));
    let stored = match read {
        Ok(read) => read?.preferences,
        Err(error) => {
            tracing::warn!(%error, "Bennu settings could not be read; following the system theme");
            return None;
        }
    };
    let theme_mode = ThemeMode::from_config_value(&stored.theme_mode)?;
    // 退役的配色值按主程序同一规则读成后继配色。
    let color_scheme = ColorSchemePreset::from_stored_value(&stored.color_scheme)?;
    Some(StoredAppearance {
        theme_mode,
        color_scheme,
        // 强调色、侧栏样式、透明度、圆角读不懂不连累配色：主程序那边会提示并改回默认。
        accent_color: stored
            .accent_color
            .as_deref()
            .and_then(AccentColor::from_config_value)
            .unwrap_or_default(),
        sidebar_style: SidebarStyle::from_config_value(&stored.sidebar_style).unwrap_or_default(),
        window_transparency: WindowTransparency::from_percent(stored.window_transparency)
            .unwrap_or_default(),
        corner_roundness: CornerRoundness::from_percent(stored.corner_roundness)
            .unwrap_or_default(),
        window_controls: window_controls_from_stored(&stored.window_controls),
        // 读不懂的和没设过的一样用默认（彩色）：主程序那边会提示并改回默认。
        file_icon_style: stored
            .file_icon_style
            .as_deref()
            .and_then(FileIconStyle::from_config_value)
            .unwrap_or_default(),
        hand_pointer_on_controls: stored.hand_pointer_on_controls.unwrap_or_default(),
        animations: stored.animations.unwrap_or(true),
        gpu_use: GpuUse::from_stored(stored.gpu_use.as_deref(), stored.gpu_acceleration)
            .unwrap_or_default(),
    })
}

/// 主程序设置里选的界面、等宽字体（空串 = 跟随系统）和正文字号（没存过 = 默认字号）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct StoredFonts {
    #[serde(default)]
    pub(crate) interface_font: String,
    #[serde(default)]
    pub(crate) monospace_font: String,
    #[serde(default)]
    pub(crate) interface_text_size: Option<u16>,
}

impl StoredFonts {
    /// 和主程序同一个换算：整个窗口按正文字号等比缩放。
    pub(crate) fn interface_scale(&self) -> f32 {
        use bennu_theme::typography::{interface_scale, nearest_text_size, DEFAULT_TEXT_SIZE};
        interface_scale(
            self.interface_text_size
                .map_or(DEFAULT_TEXT_SIZE, nearest_text_size),
        )
    }
}

/// 主程序设置里的界面语言（`system` / `english` / `chinese`，没存过 = 跟随系统）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoredLanguage {
    #[serde(default)]
    language_setting: String,
}

/// 选择窗、它打开的预览窗与主程序用同一种界面语言。每次开窗读一次：主程序里换了语言，下一个窗口就跟上。
pub(crate) fn apply_interface_language(db_path: &Path) {
    bennu_localization::set_current_language(stored_interface_language(db_path));
}

fn stored_interface_language(db_path: &Path) -> bennu_localization::UiLanguage {
    let stored = UserSettingsStore::new(db_path)
        .and_then(|store| store.read_user_preferences(&StoredLanguage::default()))
        .ok()
        .flatten()
        .map(|read| read.preferences.language_setting);
    interface_language(stored.as_deref())
}

fn interface_language(setting: Option<&str>) -> bennu_localization::UiLanguage {
    match setting {
        Some("english") => bennu_localization::UiLanguage::English,
        Some("chinese") => bennu_localization::UiLanguage::Chinese,
        _ => bennu_localization::detect_system_language(),
    }
}

/// 进程启动时读一次：字体要在第一次排版前定下，之后改了要等这个进程重启。
pub(crate) fn read_stored_fonts(db_path: &Path) -> StoredFonts {
    let read = UserSettingsStore::new(db_path)
        .and_then(|store| store.read_user_preferences(&StoredFonts::default()));
    match read {
        Ok(read) => read.map(|read| read.preferences).unwrap_or_default(),
        Err(error) => {
            tracing::warn!(%error, "Bennu settings could not be read; following the system fonts");
            StoredFonts::default()
        }
    }
}

fn load_matugen_colors() -> Option<MatugenColors> {
    let path = file_core::app_dirs::app_config_dir().join("matugen.toml");
    let document = std::fs::read_to_string(path).ok()?;
    parse_matugen_colors(&document).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bennu_theme::AppearanceMode;

    /// 字体键与主程序设置文档同名；旧文档没有这两个键时跟随系统。
    #[test]
    fn stored_fonts_read_the_application_keys() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let database = directory.path().join("state.sqlite");
        assert_eq!(read_stored_fonts(&database).interface_font, "");

        UserSettingsStore::new(&database).expect("create store");
        rusqlite::Connection::open(&database)
            .unwrap()
            .execute(
                "INSERT INTO user_preferences (preference_key, payload_json, updated_at_ms)
                 VALUES (?1, ?2, 1)",
                [
                    bennu_state::USER_PREFERENCES_KEY,
                    r#"{"theme_mode":"dark","interface_font":"Fira Sans","monospace_font":""}"#,
                ],
            )
            .unwrap();

        let fonts = read_stored_fonts(&database);
        assert_eq!(fonts.interface_font, "Fira Sans");
        assert_eq!(fonts.monospace_font, "");
        // 旧文档没有字号：默认字号，不缩放。
        assert_eq!(fonts.interface_scale(), 1.0);
    }

    #[test]
    fn the_stored_text_size_scales_the_picker_like_the_application() {
        let fonts = |size| StoredFonts {
            interface_text_size: Some(size),
            ..StoredFonts::default()
        };
        assert_eq!(fonts(13).interface_scale(), 1.0);
        assert_eq!(fonts(18).interface_scale(), 18.0 / 13.0);
        // 不在可选档位里的值按最接近的一档。
        assert_eq!(fonts(17).interface_scale(), 16.0 / 13.0);
    }

    const GENERATED: &str = include_str!("../../bennu-theme/test-data/matugen.toml");

    fn stored(theme_mode: ThemeMode, color_scheme: ColorSchemePreset) -> StoredAppearance {
        StoredAppearance {
            theme_mode,
            color_scheme,
            accent_color: AccentColor::default(),
            sidebar_style: SidebarStyle::Embedded,
            window_transparency: WindowTransparency::default(),
            corner_roundness: CornerRoundness::default(),
            gpu_use: GpuUse::default(),
            window_controls: WindowControlsConfig::default(),
            file_icon_style: FileIconStyle::default(),
            hand_pointer_on_controls: false,
            animations: true,
        }
    }

    #[test]
    fn missing_preferences_follow_the_system_mode() {
        let dark = compose(SystemLook::reported(true, None), None, None);
        assert_eq!(dark.mode, AppearanceMode::Dark);
        assert_eq!(
            compose(SystemLook::UNKNOWN, None, None).mode,
            AppearanceMode::Light
        );
    }

    #[test]
    fn the_same_preferences_give_the_main_window_and_the_chooser_the_same_colors() {
        let preferences = stored(ThemeMode::Dark, ColorSchemePreset::Nord);
        let chooser = compose(SystemLook::UNKNOWN, Some(&preferences), None);
        let main_window = ApplicationTheme::new(SystemLook::UNKNOWN).active(
            ThemeMode::Dark,
            ColorSchemePreset::Nord,
            AccentColor::Scheme,
        );
        assert_eq!(chooser, main_window);
    }

    #[test]
    fn matugen_colors_apply_only_when_selected() {
        let generated = parse_matugen_colors(GENERATED).expect("fixture must be valid");
        let selected = stored(ThemeMode::Light, ColorSchemePreset::Matugen);
        let with_file = compose(SystemLook::UNKNOWN, Some(&selected), Some(generated));
        assert_eq!(with_file.background, tondo::Color::hex(0xfdf7ff));

        let default = stored(ThemeMode::Light, ColorSchemePreset::Default);
        assert_eq!(
            compose(SystemLook::UNKNOWN, Some(&selected), None),
            compose(SystemLook::UNKNOWN, Some(&default), None)
        );
    }

    #[test]
    fn a_retired_color_scheme_is_read_as_its_successor() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let database = directory.path().join("state.sqlite");
        UserSettingsStore::new(&database).expect("create store");
        rusqlite::Connection::open(&database)
            .unwrap()
            .execute(
                "INSERT INTO user_preferences (preference_key, payload_json, updated_at_ms)
                 VALUES (?1, ?2, 1)",
                [
                    bennu_state::USER_PREFERENCES_KEY,
                    r#"{"theme_mode":"dark","color_scheme":"catppuccin-frappe"}"#,
                ],
            )
            .unwrap();

        let appearance = read_stored_appearance(&database).expect("stored appearance");

        assert_eq!(appearance.theme_mode, ThemeMode::Dark);
        assert_eq!(appearance.color_scheme, ColorSchemePreset::Catppuccin);
    }

    #[test]
    fn the_chooser_reads_the_window_style_and_ignores_an_unknown_one() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let database = directory.path().join("state.sqlite");
        UserSettingsStore::new(&database).expect("create store");
        let write = |payload: &str| {
            rusqlite::Connection::open(&database)
                .unwrap()
                .execute(
                    "INSERT OR REPLACE INTO user_preferences (preference_key, payload_json, updated_at_ms)
                     VALUES (?1, ?2, 1)",
                    [bennu_state::USER_PREFERENCES_KEY, payload],
                )
                .unwrap();
        };

        write(
            r#"{"theme_mode":"dark","color_scheme":"nord","sidebar_style":"floating","window_transparency":7,"corner_roundness":0,"gpu_acceleration":true}"#,
        );
        let appearance = read_stored_appearance(&database).expect("stored appearance");
        assert_eq!(appearance.sidebar_style, SidebarStyle::Floating);
        assert_eq!(appearance.window_transparency.percent(), 7);
        assert_eq!(appearance.corner_roundness.percent(), 0);
        assert_eq!(appearance.gpu_use, GpuUse::Always);

        write(
            r#"{"theme_mode":"dark","color_scheme":"nord","sidebar_style":"glass","window_transparency":90,"gpu_acceleration":true,"gpu_use":"off"}"#,
        );
        let appearance = read_stored_appearance(&database).expect("stored appearance");
        assert_eq!(appearance.sidebar_style, SidebarStyle::Embedded);
        assert_eq!(
            appearance.window_transparency,
            WindowTransparency::default()
        );
        assert_eq!(appearance.color_scheme, ColorSchemePreset::Nord);
        assert_eq!(appearance.gpu_use, GpuUse::Off);
    }

    #[test]
    fn the_chooser_uses_the_file_icons_the_user_chose() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let database = directory.path().join("state.sqlite");
        UserSettingsStore::new(&database).expect("create store");
        let icons_for = |payload: &str| {
            rusqlite::Connection::open(&database)
                .unwrap()
                .execute(
                    "INSERT OR REPLACE INTO user_preferences (preference_key, payload_json, updated_at_ms)
                     VALUES (?1, ?2, 1)",
                    [bennu_state::USER_PREFERENCES_KEY, payload],
                )
                .unwrap();
            read_stored_appearance(&database)
                .expect("stored appearance")
                .file_icon_style
        };

        assert_eq!(
            icons_for(r#"{"file_icon_style":"monochrome"}"#),
            FileIconStyle::Monochrome
        );
        assert_eq!(
            icons_for(r#"{"file_icon_style":"system"}"#),
            FileIconStyle::System
        );
        assert_eq!(
            icons_for(r#"{"file_icon_style":"colored"}"#),
            FileIconStyle::Colored
        );
        // 没改过（null）、旧数据（没有这个键）、认不出的值都用彩色。
        assert_eq!(
            icons_for(r#"{"file_icon_style":null}"#),
            FileIconStyle::Colored
        );
        assert_eq!(
            icons_for(r#"{"theme_mode":"dark"}"#),
            FileIconStyle::Colored
        );
        assert_eq!(
            icons_for(r#"{"file_icon_style":"neon"}"#),
            FileIconStyle::Colored
        );
    }

    #[test]
    fn the_chooser_moves_unless_the_user_switched_animations_off() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let database = directory.path().join("state.sqlite");
        UserSettingsStore::new(&database).expect("create store");
        let animations_for = |payload: &str| {
            rusqlite::Connection::open(&database)
                .unwrap()
                .execute(
                    "INSERT OR REPLACE INTO user_preferences (preference_key, payload_json, updated_at_ms)
                     VALUES (?1, ?2, 1)",
                    [bennu_state::USER_PREFERENCES_KEY, payload],
                )
                .unwrap();
            read_stored_appearance(&database)
                .expect("stored appearance")
                .animations
        };

        assert!(!animations_for(r#"{"animations":false}"#));
        // 没改过（null）、旧数据（没有这个键）都照常动。
        assert!(animations_for(r#"{"animations":null}"#));
        assert!(animations_for(r#"{"theme_mode":"dark"}"#));
    }

    #[test]
    fn the_chooser_puts_the_window_buttons_where_the_user_put_them() {
        use bennu_theme::window_controls::WindowControlVisibility;
        let directory = tempfile::tempdir().expect("temporary directory");
        let database = directory.path().join("state.sqlite");
        UserSettingsStore::new(&database).expect("create store");
        let write = |payload: &str| {
            rusqlite::Connection::open(&database)
                .unwrap()
                .execute(
                    "INSERT OR REPLACE INTO user_preferences (preference_key, payload_json, updated_at_ms)
                     VALUES (?1, ?2, 1)",
                    [bennu_state::USER_PREFERENCES_KEY, payload],
                )
                .unwrap();
        };
        let read = || read_stored_appearance(&database).expect("stored appearance");

        // 主程序存的样子：关闭放左边、最小化藏起来；认不出的边回到默认那边，
        // 认不出的按钮丢掉，没写的按钮补成默认。
        write(
            r#"{"theme_mode":"dark","color_scheme":"nord","window_controls":[
                {"kind":"close","side":"left","visible":true},
                {"kind":"minimize","side":"right","visible":false},
                {"kind":"maximize_restore","side":"top","visible":true},
                {"kind":"pin","side":"left","visible":true}]}"#,
        );
        let controls = read().window_controls;
        let close = controls.placement(WindowControlKind::Close);
        assert_eq!(close.side(), WindowControlSide::Left);
        assert_eq!(
            controls.placement(WindowControlKind::Minimize).visibility(),
            WindowControlVisibility::Hidden
        );
        assert_eq!(
            controls
                .placement(WindowControlKind::MaximizeRestore)
                .side(),
            WindowControlsConfig::default()
                .placement(WindowControlKind::MaximizeRestore)
                .side()
        );

        // 旧设置没有这个键：和主程序默认一样。
        write(r#"{"theme_mode":"dark","color_scheme":"nord"}"#);
        assert_eq!(read().window_controls, WindowControlsConfig::default());
    }

    #[test]
    fn missing_state_database_reads_as_unset() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let missing = directory.path().join("nested/absent.sqlite");
        assert!(read_stored_appearance(&missing).is_none());
    }

    #[test]
    fn a_damaged_setting_keeps_the_stored_theme_and_leaves_the_database_alone() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let database = directory.path().join("state.sqlite");
        UserSettingsStore::new(&database).expect("create store");
        let payload = r#"{"theme_mode":"dark","color_scheme":"nord","show_hidden_files":"yes"}"#;
        let stored_payload = || -> String {
            rusqlite::Connection::open(&database)
                .unwrap()
                .query_row(
                    "SELECT payload_json FROM user_preferences WHERE preference_key = ?1",
                    [bennu_state::USER_PREFERENCES_KEY],
                    |row| row.get(0),
                )
                .unwrap()
        };
        rusqlite::Connection::open(&database)
            .unwrap()
            .execute(
                "INSERT INTO user_preferences (preference_key, payload_json, updated_at_ms)
                 VALUES (?1, ?2, 1)",
                [bennu_state::USER_PREFERENCES_KEY, payload],
            )
            .unwrap();

        let appearance = read_stored_appearance(&database).expect("stored appearance");

        assert_eq!(appearance.theme_mode, ThemeMode::Dark);
        assert_eq!(appearance.color_scheme, ColorSchemePreset::Nord);
        assert_eq!(stored_payload(), payload);
        let backups = std::fs::read_dir(directory.path())
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("user-preferences-")
            })
            .count();
        assert_eq!(backups, 0);
    }

    #[test]
    fn the_interface_language_follows_the_main_program_setting() {
        use bennu_localization::UiLanguage;
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("state.sqlite");
        UserSettingsStore::new(&database).unwrap();
        let connection = rusqlite::Connection::open(&database).unwrap();
        for (stored, expected) in [
            ("chinese", UiLanguage::Chinese),
            ("english", UiLanguage::English),
        ] {
            connection
                .execute(
                    "INSERT OR REPLACE INTO user_preferences (preference_key, payload_json, updated_at_ms)
                     VALUES (?1, ?2, 1)",
                    [
                        bennu_state::USER_PREFERENCES_KEY,
                        &format!(r#"{{"language_setting":"{stored}"}}"#),
                    ],
                )
                .unwrap();
            assert_eq!(stored_interface_language(&database), expected);
        }
        assert_eq!(
            interface_language(None),
            bennu_localization::detect_system_language()
        );
    }
}
