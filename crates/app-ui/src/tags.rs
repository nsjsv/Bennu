//! 标签在界面上的样子：颜色、文件名旁的小圆点、列出来的文字。标签（名字 + 颜色）只存在文件上
//! （`file_core::tags`），这里只管怎么画。

use file_core::{DirectoryEntry, Tag, TagColor};
use iced::widget::{container, Row, Space};
use iced::{Alignment, Border, Color, Element, Length, Theme};

use crate::model::Message;

pub(crate) const TAG_DOT_SIZE: f32 = 8.0;
const TAG_DOT_SPACING: f32 = 3.0;
/// 名字旁边放不下更多：再多的在信息面板、标签列里看。
const MAX_TAG_DOTS: usize = 3;

/// 新建的标签轮流取的颜色；灰色是没记颜色的（别的程序写的）。
const ROTATION: [TagColor; 6] = [
    TagColor::Red,
    TagColor::Orange,
    TagColor::Yellow,
    TagColor::Green,
    TagColor::Blue,
    TagColor::Purple,
];

/// 新标签的颜色：已知标签里还没用过的第一个；都用过了按已有个数轮下去。
pub(crate) fn next_color(known: &[Tag]) -> TagColor {
    ROTATION
        .into_iter()
        .find(|color| !known.iter().any(|tag| tag.color == *color))
        .unwrap_or(ROTATION[known.len() % ROTATION.len()])
}

/// 颜色在界面上的样子：存储写法在 file-core，主题色和名字只有界面要。
pub(crate) trait TagColorLook {
    fn label(self) -> String;
    fn color(self, theme: &Theme) -> Color;
}

impl TagColorLook for TagColor {
    fn label(self) -> String {
        match self {
            Self::Red => tr!("Red"),
            Self::Orange => tr!("Orange"),
            Self::Yellow => tr!("Yellow"),
            Self::Green => tr!("Green"),
            Self::Blue => tr!("Blue"),
            Self::Purple => tr!("Purple"),
            Self::Gray => tr!("Gray"),
        }
    }

    /// 亮色背景上压暗一点、暗色背景上提亮一点，小圆点在两种背景上都分得清。
    fn color(self, theme: &Theme) -> Color {
        let dark = theme.extended_palette().is_dark;
        let rgb = match (self, dark) {
            (Self::Red, false) => 0xE5484D,
            (Self::Red, true) => 0xFF6369,
            (Self::Orange, false) => 0xF76B15,
            (Self::Orange, true) => 0xFF8B3E,
            (Self::Yellow, false) => 0xD9A20B,
            (Self::Yellow, true) => 0xFFD60A,
            (Self::Green, false) => 0x30A46C,
            (Self::Green, true) => 0x3DD68C,
            (Self::Blue, false) => 0x0090FF,
            (Self::Blue, true) => 0x70B8FF,
            (Self::Purple, false) => 0x8E4EC6,
            (Self::Purple, true) => 0xBF7AF0,
            (Self::Gray, false) => 0x8B8D98,
            (Self::Gray, true) => 0x9B9EA8,
        };
        Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }
}

/// 标签名用顿号（英文逗号）连起来：列表的标签列、信息面板、属性窗口同一种写法。
pub(crate) fn tag_names_text(tags: &[Tag]) -> String {
    tags.iter()
        .map(|tag| tag.name.as_str())
        .collect::<Vec<_>>()
        .join(&tr!(", "))
}

/// 条目的标签圆点；没有标签（或还没读到）时没有。
pub(crate) fn tag_dots(entry: &DirectoryEntry) -> Option<Element<'static, Message>> {
    let tags = entry.tags().filter(|tags| !tags.is_empty())?;
    let dots = tags.iter().take(MAX_TAG_DOTS).map(|tag| tag_dot(tag.color));
    Some(
        Row::with_children(dots)
            .spacing(TAG_DOT_SPACING)
            .align_y(Alignment::Center)
            .into(),
    )
}

pub(crate) fn tag_dot(color: TagColor) -> Element<'static, Message> {
    container(
        Space::new()
            .width(Length::Fixed(TAG_DOT_SIZE))
            .height(Length::Fixed(TAG_DOT_SIZE)),
    )
    .style(move |theme: &Theme| container::Style {
        background: Some(color.color(theme).into()),
        border: Border {
            radius: (TAG_DOT_SIZE / 2.0).into(),
            ..Border::default()
        },
        ..container::Style::default()
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str, color: TagColor) -> Tag {
        Tag {
            name: file_core::TagName::parse(name).unwrap(),
            color,
        }
    }

    #[test]
    fn new_tags_take_the_first_unused_color_then_go_round() {
        let mut known = Vec::new();
        assert_eq!(next_color(&known), TagColor::Red);
        known.extend([tag("a", TagColor::Red), tag("b", TagColor::Yellow)]);
        assert_eq!(next_color(&known), TagColor::Orange);
        for (name, color) in [
            ("c", TagColor::Orange),
            ("d", TagColor::Green),
            ("e", TagColor::Blue),
            ("f", TagColor::Purple),
        ] {
            known.push(tag(name, color));
        }
        assert_eq!(next_color(&known), TagColor::Red);
        known.push(tag("g", TagColor::Red));
        assert_eq!(next_color(&known), TagColor::Orange);
    }
}
