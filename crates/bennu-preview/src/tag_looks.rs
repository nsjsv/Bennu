//! 标签在界面上的样子：颜色、文件名旁的小圆点。标签（名字 + 颜色）只存在文件上
//! （`file_core::tags`），这里只管怎么画；主程序和选择窗共用。

use bennu_localization::tr;
use file_core::{DirectoryEntry, TagColor};
use iced::widget::{container, Row, Space};
use iced::{Alignment, Border, Color, Element, Length, Theme};

pub const TAG_DOT_SIZE: f32 = 8.0;
const TAG_DOT_SPACING: f32 = 3.0;
/// 名字旁边放不下更多：再多的在信息面板、标签列里看。
const MAX_TAG_DOTS: usize = 3;

/// 颜色在界面上的样子：存储写法在 file-core，主题色和名字只有界面要。
pub trait TagColorLook {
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

/// 条目的标签圆点；没有标签（或还没读到）时没有。
pub fn tag_dots<Message: 'static>(entry: &DirectoryEntry) -> Option<Element<'static, Message>> {
    let tags = entry.tags().filter(|tags| !tags.is_empty())?;
    let dots = tags.iter().take(MAX_TAG_DOTS).map(|tag| tag_dot(tag.color));
    Some(
        Row::with_children(dots)
            .spacing(TAG_DOT_SPACING)
            .align_y(Alignment::Center)
            .into(),
    )
}

pub fn tag_dot<Message: 'static>(color: TagColor) -> Element<'static, Message> {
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
