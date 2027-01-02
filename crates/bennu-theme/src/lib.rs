//! Bennu 共享主题库：主程序（app-ui）与 portal-backend（FileChooser）共用
//! 的唯一主题来源。持有 Material 角色模型（UiColorRoles）、主题优先级裁决
//! （ApplicationTheme::active）、内置配色、Matugen 文件解析，以及共享的
//! 图标和几何常量。消费者各自组合。

use tondo::Color;

mod catalog;
mod matugen;
mod presets;
mod scheme;

pub mod address_bar;
pub mod entry_badges;
pub mod file_icons;
pub mod font_families;
pub mod icon_grid_geometry;
pub mod icons;
pub mod list_rows;
pub mod measured_text;
pub mod typography;
pub mod verification_icons;
pub mod virtual_range;
pub mod window_controls;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceMode {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
    Automatic,
}

impl ThemeMode {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::Automatic];

    pub fn from_config_value(value: &str) -> Option<Self> {
        match value {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            "automatic" => Some(Self::Automatic),
            _ => None,
        }
    }

    pub const fn config_value(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Automatic => "automatic",
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Light => bennu_localization::tr!("Light"),
            Self::Dark => bennu_localization::tr!("Dark"),
            Self::Automatic => bennu_localization::tr!("Automatic"),
        }
    }

    fn resolve(self, detected: AppearanceMode) -> AppearanceMode {
        match self {
            Self::Light => AppearanceMode::Light,
            Self::Dark => AppearanceMode::Dark,
            Self::Automatic => detected,
        }
    }
}

pub use catalog::{AccentColor, ColorSchemePreset};
pub use matugen::{parse_matugen_colors, read_matugen_colors_file, MatugenColors};
pub use scheme::label_on;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiColorRoles {
    pub mode: AppearanceMode,
    pub background: Color,
    pub on_background: Color,
    pub surface: Color,
    pub surface_dim: Color,
    pub surface_bright: Color,
    pub surface_container_lowest: Color,
    pub surface_container_low: Color,
    pub surface_container: Color,
    pub surface_container_high: Color,
    pub surface_container_highest: Color,
    pub on_surface: Color,
    pub on_surface_variant: Color,
    pub outline: Color,
    pub outline_variant: Color,
    pub primary: Color,
    pub on_primary: Color,
    pub primary_container: Color,
    pub on_primary_container: Color,
    pub secondary: Color,
    pub on_secondary: Color,
    pub secondary_container: Color,
    pub on_secondary_container: Color,
    pub tertiary: Color,
    pub on_tertiary: Color,
    pub tertiary_container: Color,
    pub on_tertiary_container: Color,
    pub error: Color,
    pub on_error: Color,
    pub error_container: Color,
    pub on_error_container: Color,
}

/// 系统说的样子。读到系统设置之前、或桌面没有设置 portal 时是浅色、没有强调色。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SystemLook {
    /// “自动”模式用。
    pub mode: AppearanceMode,
    /// [`ColorSchemePreset::System`] 用。
    pub accent: Option<Color>,
}

impl SystemLook {
    pub const UNKNOWN: Self = Self {
        mode: AppearanceMode::Light,
        accent: None,
    };

    /// 桌面给的：偏不偏好深色，强调色是 0 到 1 的 sRGB。
    pub fn reported(prefers_dark: bool, accent: Option<[f32; 3]>) -> Self {
        Self {
            mode: match prefers_dark {
                true => AppearanceMode::Dark,
                false => AppearanceMode::Light,
            },
            accent: accent.map(|[r, g, b]| Color::rgba(r, g, b, 1.0)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ApplicationTheme {
    system: SystemLook,
    matugen: Option<MatugenColors>,
}

impl ApplicationTheme {
    pub fn new(system: SystemLook) -> Self {
        Self {
            system,
            matugen: None,
        }
    }

    /// 所有窗口的主题都从这里来：选中的配色在当前深浅下的三色，经同一个层次计算。
    pub fn active(
        &self,
        theme_mode: ThemeMode,
        color_scheme: ColorSchemePreset,
        accent: AccentColor,
    ) -> UiColorRoles {
        self.scheme_roles(theme_mode, color_scheme, accent)
    }

    /// 设置页缩略图用：与 `active` 同源，不会和真正换上的颜色有出入。
    pub fn scheme_roles(
        &self,
        theme_mode: ThemeMode,
        color_scheme: ColorSchemePreset,
        accent: AccentColor,
    ) -> UiColorRoles {
        let mode = self.effective_mode(theme_mode);
        let mut colors = match (color_scheme, &self.matugen) {
            (ColorSchemePreset::Matugen, Some(matugen)) => matugen.for_mode(mode),
            _ => presets::colors(color_scheme, mode, self.system.accent),
        };
        if let Some(chosen) = accent.color(mode) {
            colors.accent = chosen;
        }
        UiColorRoles::derive(mode, colors)
    }

    pub fn effective_mode(&self, theme_mode: ThemeMode) -> AppearanceMode {
        theme_mode.resolve(self.system.mode)
    }

    pub fn matugen_available(&self) -> bool {
        self.matugen.is_some()
    }

    pub fn system_accent_available(&self) -> bool {
        self.system.accent.is_some()
    }

    pub fn replace_system(&mut self, system: SystemLook) {
        self.system = system;
    }

    pub fn replace_matugen(&mut self, matugen: Option<MatugenColors>) {
        self.matugen = matugen;
    }
}

pub(crate) fn parse_hex_color(value: &str, field: &str) -> Result<Color, String> {
    let bytes = value.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' {
        return Err(format!("{field} must use #RRGGBB"));
    }

    let mut channels = [0_u8; 3];
    for (channel, pair) in channels.iter_mut().zip(bytes[1..].chunks_exact(2)) {
        *channel = (hex_nibble(pair[0]).ok_or_else(|| format!("{field} must use #RRGGBB"))? << 4)
            | hex_nibble(pair[1]).ok_or_else(|| format!("{field} must use #RRGGBB"))?;
    }

    Ok(Color::rgba(
        f32::from(channels[0]) / 255.0,
        f32::from(channels[1]) / 255.0,
        f32::from(channels[2]) / 255.0,
        1.0,
    ))
}

/// `#rrggbb`，拼进 SVG 用（透明度另给）。
pub fn hex_color(color: Color) -> String {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(color.r),
        channel(color.g),
        channel(color.b)
    )
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
