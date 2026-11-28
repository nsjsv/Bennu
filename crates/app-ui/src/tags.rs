//! 标签在界面上的样子：颜色、文件名旁的小圆点、列出来的文字。文件里只存标签名（别的程序
//! 认得的就这些），颜色只存在本软件设置里；没设过颜色的标签按灰色画。

use std::collections::BTreeMap;

use file_core::{tag_key, DirectoryEntry, TagName};
use iced::widget::{container, Row, Space};
use iced::{Alignment, Border, Color, Element, Length, Theme};

use crate::model::Message;

pub(crate) const TAG_DOT_SIZE: f32 = 8.0;
const TAG_DOT_SPACING: f32 = 3.0;
/// 名字旁边放不下更多：再多的在信息面板、标签列里看。
const MAX_TAG_DOTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TagColor {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Gray,
}

impl TagColor {
    pub(crate) const ALL: [Self; 7] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
        Self::Gray,
    ];

    /// 新建的标签轮流取的颜色；灰色留给没设过颜色的。
    const ROTATION: [Self; 6] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
    ];

    pub(crate) fn config_value(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Gray => "gray",
        }
    }

    pub(crate) fn from_config_value(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|color| color.config_value() == value)
    }

    pub(crate) fn label(self) -> String {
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
    pub(crate) fn color(self, theme: &Theme) -> Color {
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

/// 标签名（按比较写法）→ 颜色。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TagColors {
    by_key: BTreeMap<String, TagColor>,
}

impl TagColors {
    pub(crate) fn from_persisted(entries: impl IntoIterator<Item = (String, TagColor)>) -> Self {
        Self {
            by_key: entries
                .into_iter()
                .map(|(name, color)| (tag_key(&name), color))
                .collect(),
        }
    }

    pub(crate) fn persisted(&self) -> impl Iterator<Item = (&str, TagColor)> {
        self.by_key
            .iter()
            .map(|(key, color)| (key.as_str(), *color))
    }

    pub(crate) fn color_of(&self, tag: &TagName) -> TagColor {
        self.by_key
            .get(&tag.key())
            .copied()
            .unwrap_or(TagColor::Gray)
    }

    pub(crate) fn set(&mut self, tag: &TagName, color: TagColor) {
        self.by_key.insert(tag.key(), color);
    }

    pub(crate) fn has_color(&self, tag: &TagName) -> bool {
        self.by_key.contains_key(&tag.key())
    }

    /// 新建标签的颜色：还没被哪个标签用上的第一个；都用过了按已有个数轮下去。
    pub(crate) fn next_color(&self) -> TagColor {
        TagColor::ROTATION
            .into_iter()
            .find(|color| !self.by_key.values().any(|used| used == color))
            .unwrap_or(TagColor::ROTATION[self.by_key.len() % TagColor::ROTATION.len()])
    }
}

/// 标签名用顿号（英文逗号）连起来：列表的标签列、信息面板、属性窗口同一种写法。
pub(crate) fn tag_names_text(tags: &[TagName]) -> String {
    tags.iter()
        .map(TagName::as_str)
        .collect::<Vec<_>>()
        .join(&tr!(", "))
}

/// 条目的标签圆点；没有标签（或还没读到）时没有。
pub(crate) fn tag_dots(
    entry: &DirectoryEntry,
    colors: &TagColors,
) -> Option<Element<'static, Message>> {
    let tags = entry.tags().filter(|tags| !tags.is_empty())?;
    let dots = tags
        .iter()
        .take(MAX_TAG_DOTS)
        .map(|tag| tag_dot(colors.color_of(tag)));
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

    fn tag(name: &str) -> TagName {
        TagName::parse(name).unwrap()
    }

    #[test]
    fn tags_without_a_color_are_gray_and_names_ignore_case() {
        let mut colors = TagColors::default();
        assert_eq!(colors.color_of(&tag("工作")), TagColor::Gray);
        colors.set(&tag("Work"), TagColor::Blue);
        assert_eq!(colors.color_of(&tag("work")), TagColor::Blue);
    }

    #[test]
    fn new_tags_take_the_first_unused_color_then_go_round() {
        let mut colors = TagColors::default();
        assert_eq!(colors.next_color(), TagColor::Red);
        colors.set(&tag("a"), TagColor::Red);
        colors.set(&tag("b"), TagColor::Yellow);
        assert_eq!(colors.next_color(), TagColor::Orange);
        for (name, color) in [("c", TagColor::Orange), ("d", TagColor::Green)] {
            colors.set(&tag(name), color);
        }
        colors.set(&tag("e"), TagColor::Blue);
        colors.set(&tag("f"), TagColor::Purple);
        assert_eq!(colors.next_color(), TagColor::Red);
        colors.set(&tag("g"), TagColor::Red);
        assert_eq!(colors.next_color(), TagColor::Orange);
    }

    #[test]
    fn colors_round_trip_through_their_config_values() {
        for color in TagColor::ALL {
            assert_eq!(
                TagColor::from_config_value(color.config_value()),
                Some(color)
            );
        }
        assert_eq!(TagColor::from_config_value("teal"), None);
    }
}
