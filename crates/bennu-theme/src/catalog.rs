use bennu_localization::tr;
use tondo::Color;

use super::AppearanceMode;

/// 强调色：选中、开关、主按钮、焦点用的那个颜色。跟着配色走，或者自己挑一个，挑的换哪套配色都带着。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccentColor {
    /// 配色自带的。
    #[default]
    Scheme,
    Blue,
    Purple,
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
}

impl AccentColor {
    /// 设置页的顺序：配色自带的在前，别的按色相绕一圈。
    pub const ALL: [Self; 9] = [
        Self::Scheme,
        Self::Blue,
        Self::Purple,
        Self::Pink,
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Teal,
    ];

    pub fn from_config_value(value: &str) -> Option<Self> {
        let mut all = Self::ALL.into_iter();
        all.find(|accent| accent.config_value() == value)
    }

    pub const fn config_value(self) -> &'static str {
        match self {
            Self::Scheme => "scheme",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Pink => "pink",
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Teal => "teal",
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Scheme => tr!("From the color scheme"),
            Self::Blue => tr!("Blue"),
            Self::Purple => tr!("Purple"),
            Self::Pink => tr!("Pink"),
            Self::Red => tr!("Red"),
            Self::Orange => tr!("Orange"),
            Self::Yellow => tr!("Yellow"),
            Self::Green => tr!("Green"),
            Self::Teal => tr!("Teal"),
        }
    }

    /// 自己挑的那个颜色；跟着配色时没有。各色相一样亮、一样浓，挑哪个都和界面别处一样沉得住；深色下亮一档、淡一点。
    pub(crate) fn color(self, mode: AppearanceMode) -> Option<Color> {
        let hue = match self {
            Self::Scheme => return None,
            Self::Blue => 255.0,
            Self::Purple => 300.0,
            Self::Pink => 352.0,
            Self::Red => 24.0,
            Self::Orange => 50.0,
            Self::Yellow => 84.0,
            Self::Green => 152.0,
            Self::Teal => 205.0,
        };
        let (lightness, chroma) = match mode {
            AppearanceMode::Light => (0.56, 0.15),
            AppearanceMode::Dark => (0.74, 0.12),
        };
        Some(Color::oklch(lightness, chroma, hue))
    }
}

/// 设置里能选的配色。每套只有一深一浅，跟着深浅模式走，没有子版本。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorSchemePreset {
    Default,
    /// 默认配色换上系统的强调色；系统没设时和默认一样。
    System,
    Claude,
    Catppuccin,
    Everforest,
    Gruvbox,
    Nord,
    TokyoNight,
    Matugen,
}

impl ColorSchemePreset {
    /// 设置页的顺序：默认、跟系统的在前，出名配色按字母，壁纸取色最后。
    pub const ALL: [Self; 9] = [
        Self::Default,
        Self::System,
        Self::Claude,
        Self::Catppuccin,
        Self::Everforest,
        Self::Gruvbox,
        Self::Nord,
        Self::TokyoNight,
        Self::Matugen,
    ];

    fn from_config_value(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.config_value() == value)
    }

    /// 读存储的配色值：除了现在的值，也认 2026-11-10 删掉的配色——变体读成同一家的
    /// 经典版，整家删掉的和“自定义”读成默认。它们不算“读不懂”，不提示用户，
    /// 下次保存时写成新值。
    pub fn from_stored_value(value: &str) -> Option<Self> {
        Self::from_config_value(value).or(match value {
            "catppuccin-frappe" | "catppuccin-macchiato" => Some(Self::Catppuccin),
            "everforest-hard" | "everforest-soft" => Some(Self::Everforest),
            "gruvbox-hard" | "gruvbox-soft" => Some(Self::Gruvbox),
            "tokyo-night-storm" | "tokyo-night-moon" => Some(Self::TokyoNight),
            "dracula"
            | "github"
            | "github-dimmed"
            | "github-high-contrast"
            | "github-colorblind"
            | "github-tritanopia"
            | "kanagawa"
            | "kanagawa-dragon"
            | "one"
            | "rose-pine"
            | "rose-pine-moon"
            | "solarized"
            | "custom" => Some(Self::Default),
            _ => None,
        })
    }

    pub const fn config_value(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::System => "system",
            Self::Claude => "claude",
            Self::Catppuccin => "catppuccin",
            Self::Everforest => "everforest",
            Self::Gruvbox => "gruvbox",
            Self::Nord => "nord",
            Self::TokyoNight => "tokyo-night",
            Self::Matugen => "matugen",
        }
    }

    /// 主题的固定名，不随语言变。
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::System => "System accent",
            Self::Claude => "Claude",
            Self::Catppuccin => "Catppuccin",
            Self::Everforest => "Everforest",
            Self::Gruvbox => "Gruvbox",
            Self::Nord => "Nord",
            Self::TokyoNight => "Tokyo Night",
            Self::Matugen => "Matugen",
        }
    }

    /// 设置页里的名字：配色专名照原样，不是专名的翻译。
    pub fn display_label(self) -> String {
        match self {
            Self::Default => tr!("Default"),
            Self::System => tr!("System accent"),
            preset => preset.label().to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_values_are_stable_and_round_trip() {
        assert_eq!(
            ColorSchemePreset::ALL.map(ColorSchemePreset::config_value),
            [
                "default",
                "system",
                "claude",
                "catppuccin",
                "everforest",
                "gruvbox",
                "nord",
                "tokyo-night",
                "matugen",
            ]
        );
        for preset in ColorSchemePreset::ALL {
            assert_eq!(
                ColorSchemePreset::from_stored_value(preset.config_value()),
                Some(preset)
            );
        }
    }

    #[test]
    fn retired_values_map_to_the_classic_variant_or_the_default_scheme() {
        for (stored, expected) in [
            ("catppuccin-frappe", ColorSchemePreset::Catppuccin),
            ("catppuccin-macchiato", ColorSchemePreset::Catppuccin),
            ("everforest-hard", ColorSchemePreset::Everforest),
            ("gruvbox-soft", ColorSchemePreset::Gruvbox),
            ("tokyo-night-storm", ColorSchemePreset::TokyoNight),
            ("tokyo-night-moon", ColorSchemePreset::TokyoNight),
            ("dracula", ColorSchemePreset::Default),
            ("github-dimmed", ColorSchemePreset::Default),
            ("rose-pine", ColorSchemePreset::Default),
            ("custom", ColorSchemePreset::Default),
        ] {
            assert_eq!(
                ColorSchemePreset::from_stored_value(stored),
                Some(expected),
                "{stored}"
            );
            // 只有读存储的边界认退役值；新写入的值只能是现在的 8 个。
            assert_eq!(ColorSchemePreset::from_config_value(stored), None);
        }
        assert_eq!(ColorSchemePreset::from_stored_value("sepia"), None);
    }
}
