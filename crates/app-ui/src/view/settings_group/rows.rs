//! 卡片行的骨架：每种行一个函数，统一内边距、最矮高度、标题与附注的排法。
//! 行的种类是不同概念（开关、输入、跳转……），所以拆成不同函数，不用种类参数。

use iced::alignment::Vertical;
use iced::widget::{button, column, container, row, Column, Row, Space};
use iced::{Alignment, Element, Length, Padding, Theme};

use crate::model::Message;
use bennu_preview::panel_text::readable_text;
use bennu_theme::icons::{rotated_chevron_right_view, IconTone};
use bennu_theme::metrics::{ROW_MIN_HEIGHT, ROW_PADDING_X, ROW_PADDING_Y};
use bennu_theme::typography::CAPTION_SIZE;

use super::{card_row_button_style, SettingsRow};
use crate::appearance::muted_text_color;

const ROW_ICON_SIZE: f32 = 14.0;
pub(super) const LABEL_SPACING: f32 = 2.0;
pub(super) const ROW_CONTENT_SPACING: f32 = 12.0;

/// 右边放一个按自身宽度的控件（按钮、图标按钮）的行。
pub(in crate::view) fn control_row<'a>(
    title: String,
    hint: Option<String>,
    control: impl Into<Element<'a, Message>>,
) -> SettingsRow<'a> {
    framed(
        row![labels(title, hint), control.into()]
            .spacing(ROW_CONTENT_SPACING)
            .align_y(Alignment::Center),
    )
}

/// 展开后的内容本身就是卡片行（标题 + 控件）时用：头部一行，下面接这些行，
/// 行间照常有分隔线，不再套一层内边距。
pub(in crate::view) fn expander_rows<'a>(
    title: String,
    summary: impl Into<Element<'a, Message>>,
    toggle: Message,
    rows: Option<Vec<SettingsRow<'a>>>,
) -> Vec<SettingsRow<'a>> {
    let Some(rows) = rows else {
        return vec![expander_header(title, Some(summary.into()), toggle)];
    };
    std::iter::once(expander_header(title, None, toggle))
        .chain(rows)
        .collect()
}

/// 折叠时 `summary` 是 Some（显示在右边），展开时是 None、箭头转下。
fn expander_header<'a>(
    title: String,
    summary: Option<Element<'a, Message>>,
    toggle: Message,
) -> SettingsRow<'a> {
    let rotation = if summary.is_some() { 0.0 } else { 90.0 };
    let mut header = row![
        rotated_chevron_right_view(rotation, ROW_ICON_SIZE)
            .style(bennu_theme::icons::icon_tone_style(IconTone::Normal)),
        readable_text(title).width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(summary) = summary {
        header = header.push(summary);
    }
    clickable(header, toggle)
}

/// 自带布局的内容（草图定稿的编辑器、配色网格）：只套统一的行内边距。
pub(in crate::view) fn custom_row<'a>(content: impl Into<Element<'a, Message>>) -> SettingsRow<'a> {
    framed(content)
}

/// 标题，下面可以有一行灰色小字。
fn labels(title: String, hint: Option<String>) -> Column<'static, Message> {
    let mut labels = column![readable_text(title).width(Length::Fill)]
        .spacing(LABEL_SPACING)
        .width(Length::Fill);
    if let Some(hint) = hint {
        labels = labels.push(
            readable_text(hint)
                .size(CAPTION_SIZE)
                .style(|theme: &Theme| iced::widget::text::Style {
                    color: Some(muted_text_color(theme)),
                }),
        );
    }
    labels
}

/// 行里放一根撑子：单行的行也至少 `ROW_MIN_HEIGHT` 高，有没有控件都一样。
fn with_min_height<'a>(content: impl Into<Element<'a, Message>>) -> Row<'a, Message> {
    row![
        container(content)
            .width(Length::Fill)
            .align_y(Vertical::Center),
        row_height_strut(),
    ]
    .align_y(Alignment::Center)
}

/// 撑子宽 1 而不是 0：iced 的 Row::push 把宽或高为 0 的子元素当“空”直接丢掉
/// （`Size::is_void`），0 宽的撑子根本进不了布局，行就塌回文字高度。
fn row_height_strut() -> Space {
    Space::new()
        .width(Length::Fixed(1.0))
        .height(Length::Fixed(ROW_MIN_HEIGHT - 2.0 * ROW_PADDING_Y))
}

fn framed<'a>(content: impl Into<Element<'a, Message>>) -> SettingsRow<'a> {
    framed_with_padding(content, Padding::from([ROW_PADDING_Y, ROW_PADDING_X]))
}

fn framed_with_padding<'a>(
    content: impl Into<Element<'a, Message>>,
    padding: Padding,
) -> SettingsRow<'a> {
    SettingsRow(
        container(with_min_height(content))
            .padding(padding)
            .width(Length::Fill)
            .into(),
    )
}

fn clickable<'a>(content: impl Into<Element<'a, Message>>, message: Message) -> SettingsRow<'a> {
    SettingsRow(
        button(with_min_height(content))
            .on_press(message)
            .padding([ROW_PADDING_Y, ROW_PADDING_X])
            .width(Length::Fill)
            .style(card_row_button_style())
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::row_height_strut;
    use iced::advanced::Widget;

    #[test]
    fn row_height_strut_survives_row_push() {
        let strut = row_height_strut();
        let hint = Widget::<crate::model::Message, iced::Theme, iced::Renderer>::size_hint(&strut);
        assert!(!hint.is_void(), "iced Row drops void children");
    }
}
