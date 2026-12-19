//! 标签在界面上的样子：颜色、文件名旁的小圆点。标签（名字 + 颜色）只存在文件上
//! （`file_core::tags`），这里只管怎么画；主程序和选择窗共用。

use bennu_localization::tr;
use bennu_theme::styles::{button_surface_color, muted_text_color};
use bennu_theme::typography::SMALL_SIZE;
use file_core::{DirectoryEntry, TagColor};
use iced::widget::text::LineHeight;
use iced::widget::{container, text, Row, Space, Stack};
use iced::{Alignment, Border, Color, Element, Length, Padding, Theme};

pub const TAG_DOT_SIZE: f32 = 8.0;
const TAG_DOT_SPACING: f32 = 3.0;
/// 名字旁边最多这么多个圆点；再多就少画一个、换成「+N」，看得出还有（全部在信息面板、标签列里看）。
const MAX_TAG_DOTS: usize = 3;
/// 一行里同名不同色的几个圆点交叠成一簇，每个往右错这么多：三个正好一个图标宽。
const CLUSTER_STEP: f32 = 4.0;
const MAX_CLUSTER_DOTS: usize = 3;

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

    fn color(self, theme: &Theme) -> Color {
        let rgb = tag_rgb(self, theme.extended_palette().is_dark);
        Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }
}

/// 标签色的 0xRRGGBB：亮色背景上压暗一点、暗色背景上提亮一点，小圆点在两种背景上都分得清。iced 和 Tondo 的窗口
/// 都按它画。
pub fn tag_rgb(color: TagColor, dark: bool) -> u32 {
    match (color, dark) {
        (TagColor::Red, false) => 0xE5484D,
        (TagColor::Red, true) => 0xFF6369,
        (TagColor::Orange, false) => 0xF76B15,
        (TagColor::Orange, true) => 0xFF8B3E,
        (TagColor::Yellow, false) => 0xD9A20B,
        (TagColor::Yellow, true) => 0xFFD60A,
        (TagColor::Green, false) => 0x30A46C,
        (TagColor::Green, true) => 0x3DD68C,
        (TagColor::Blue, false) => 0x0090FF,
        (TagColor::Blue, true) => 0x70B8FF,
        (TagColor::Purple, false) => 0x8E4EC6,
        (TagColor::Purple, true) => 0xBF7AF0,
        (TagColor::Gray, false) => 0x8B8D98,
        (TagColor::Gray, true) => 0x9B9EA8,
    }
}

/// 条目的标签圆点；没有标签（或还没读到）时没有。
pub fn tag_dots<Message: 'static>(entry: &DirectoryEntry) -> Option<Element<'static, Message>> {
    let tags = entry.tags().filter(|tags| !tags.is_empty())?;
    let (shown, more) = dots_and_more(tags.len());
    let dots = tags.iter().take(shown).map(|tag| tag_dot(tag.color));
    Some(
        Row::with_children(dots)
            .push(more.map(more_tags_badge))
            .spacing(TAG_DOT_SPACING)
            .align_y(Alignment::Center)
            .into(),
    )
}

/// 画几个圆点、后面「+几」。
fn dots_and_more(count: usize) -> (usize, Option<usize>) {
    if count <= MAX_TAG_DOTS {
        (count, None)
    } else {
        (MAX_TAG_DOTS - 1, Some(count - (MAX_TAG_DOTS - 1)))
    }
}

/// 「+N」带一个圆角底：图标视图里它压在缩略图上，没有底看不清；列表里同一个样子。
fn more_tags_badge<Message: 'static>(more: usize) -> Element<'static, Message> {
    container(
        text(format!("+{more}"))
            .size(SMALL_SIZE)
            .line_height(LineHeight::Relative(1.0)),
    )
    .padding([1.0, 4.0])
    .style(|theme: &Theme| container::Style {
        background: Some(button_surface_color(theme).into()),
        text_color: Some(muted_text_color(theme)),
        border: Border {
            radius: SMALL_SIZE.into(),
            ..Border::default()
        },
        ..container::Style::default()
    })
    .into()
}

/// 一个条目的标签圆点画几个、后面「+几」：最多 [`MAX_TAG_DOTS`] 个，再多就少画一个换成「+N」。
pub fn shown_tag_dots(count: usize) -> (usize, Option<usize>) {
    dots_and_more(count)
}

/// 一个标签名的几种颜色交叠成一簇（侧栏同名不同色合成的一行）；没有颜色时是空的。
pub fn tag_color_cluster<Message: 'static>(colors: &[TagColor]) -> Element<'static, Message> {
    Stack::with_children(
        colors
            .iter()
            .take(MAX_CLUSTER_DOTS)
            .enumerate()
            .map(|(index, &color)| {
                container(tag_dot(color))
                    .padding(Padding::ZERO.left(index as f32 * CLUSTER_STEP))
                    .into()
            }),
    )
    .into()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_than_three_tags_show_two_dots_and_the_rest_as_a_count() {
        assert_eq!(dots_and_more(1), (1, None));
        assert_eq!(dots_and_more(3), (3, None));
        assert_eq!(dots_and_more(4), (2, Some(2)));
        assert_eq!(dots_and_more(9), (2, Some(7)));
    }
}
