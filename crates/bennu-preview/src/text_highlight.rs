//! 文本预览语法高亮的配色（分词在 [`tondo_ui::highlight`]）。搬到 Tondo 以后颜色在 Tondo 的主题里，这份跟着删。

use iced::Color;
use tondo_ui::highlight::TokenKind;

/// 记号配色：浅色、深色各一套，跟随应用的明暗。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HighlightPalette {
    #[default]
    Light,
    Dark,
}

impl HighlightPalette {
    /// 跟随应用当前的明暗。
    pub fn for_theme(theme: &iced::Theme) -> Self {
        match bennu_theme::ui_colors(theme).mode {
            bennu_theme::AppearanceMode::Light => Self::Light,
            bennu_theme::AppearanceMode::Dark => Self::Dark,
        }
    }

    /// 搜索匹配的底色：浅黄；深色主题底本来就深，透明度低一点。
    pub fn match_background(self) -> Color {
        match self {
            Self::Light => Color::from_rgba8(250, 204, 21, 0.38),
            Self::Dark => Color::from_rgba8(250, 204, 21, 0.24),
        }
    }

    /// 当前匹配的底色：橙，和其他匹配分得开。
    pub fn current_match_background(self) -> Color {
        match self {
            Self::Light => Color::from_rgba8(249, 115, 22, 0.55),
            Self::Dark => Color::from_rgba8(251, 146, 60, 0.55),
        }
    }

    /// 行内代码的淡底。
    pub fn inline_code_background(self) -> Color {
        match self {
            Self::Light => Color::from_rgba8(0, 0, 0, 0.06),
            Self::Dark => Color::from_rgba8(255, 255, 255, 0.08),
        }
    }

    pub fn color(self, kind: TokenKind) -> Color {
        let hex = match (self, kind) {
            (Self::Light, TokenKind::Comment) => 0x6a737d,
            (Self::Light, TokenKind::String) => 0x1a7f37,
            (Self::Light, TokenKind::Escape | TokenKind::Number | TokenKind::Attribute) => 0xb35900,
            (Self::Light, TokenKind::Constant | TokenKind::Heading) => 0x0550ae,
            (Self::Light, TokenKind::Keyword) => 0xa626a4,
            (Self::Light, TokenKind::Type) => 0x0e7490,
            (Self::Light, TokenKind::Function | TokenKind::Link) => 0x4f46e5,
            (Self::Light, TokenKind::Tag | TokenKind::Invalid | TokenKind::Deleted) => 0xc4302b,
            (Self::Light, TokenKind::Inserted) => 0x1a7f37,
            (Self::Dark, TokenKind::Comment) => 0x8b949e,
            (Self::Dark, TokenKind::String | TokenKind::Inserted) => 0x98c379,
            (Self::Dark, TokenKind::Escape | TokenKind::Number | TokenKind::Attribute) => 0xd19a66,
            (Self::Dark, TokenKind::Constant | TokenKind::Heading | TokenKind::Link) => 0x61afef,
            (Self::Dark, TokenKind::Keyword) => 0xc678dd,
            (Self::Dark, TokenKind::Type) => 0x56b6c2,
            (Self::Dark, TokenKind::Function) => 0x82aaff,
            (Self::Dark, TokenKind::Tag | TokenKind::Invalid | TokenKind::Deleted) => 0xe06c75,
        };
        Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
    }
}

#[cfg(test)]
#[path = "text_highlight_tests.rs"]
mod tests;
