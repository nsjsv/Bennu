//! 卡片行的骨架：每种行一个函数，统一内边距、最矮高度、标题与附注的排法。
//! 行的种类是不同概念（开关、输入、跳转……），所以拆成不同函数，不用种类参数。

use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, row, Column, Row, Space};
use iced::{Alignment, Element, Length, Padding, Theme};

use crate::model::Message;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{progress_bar, spinner};
use bennu_theme::icons::{rotated_chevron_right_view, IconTone};
use bennu_theme::metrics::{ROW_MIN_HEIGHT, ROW_PADDING_X, ROW_PADDING_Y};
use bennu_theme::typography::CAPTION_SIZE;
use bennu_theme::ui_colors;

use super::beside_or_below::beside_or_below;
use super::{card_row_button_style, RowNote, SettingsRow};
use crate::appearance::muted_text_color;

const ROW_ICON_SIZE: f32 = 14.0;
pub(super) const LABEL_SPACING: f32 = 2.0;
pub(super) const ROW_CONTENT_SPACING: f32 = 12.0;

/// 右边放一个按自身宽度的控件（按钮、图标按钮）的行。
pub(in crate::view) fn control_row<'a>(
    title: String,
    note: Option<RowNote>,
    control: impl Into<Element<'a, Message>>,
) -> SettingsRow<'a> {
    framed(
        row![labels(title, note), control.into()]
            .spacing(ROW_CONTENT_SPACING)
            .align_y(Alignment::Center),
    )
}

/// 右边的控件缩不了（分段按钮、一串控件）：标题在旁边放得下一行就并排，放不下控件挪到下面。
/// `title` 按自身宽度给出。
pub(in crate::view) fn wide_control_row<'a>(
    title: impl Into<Element<'a, Message>>,
    note: Option<Element<'a, Message>>,
    control: impl Into<Element<'a, Message>>,
) -> SettingsRow<'a> {
    framed(beside_or_below(title, note, control))
}

/// 整行就是一个按钮；`None` = 暂时不可点（比如操作正在进行）。
pub(in crate::view) fn action_row(
    title: String,
    note: Option<RowNote>,
    message: Option<Message>,
) -> SettingsRow<'static> {
    styled_button_row(labels(title, note), message, card_row_button_style())
}

/// 只有标题和附注的说明行（诊断结论、状态说明）。
pub(in crate::view) fn label_row(title: String, note: Option<RowNote>) -> SettingsRow<'static> {
    framed(labels(title, note))
}

/// 左边标题，右边灰色的值。值长（属性窗口里的路径）时在右边那块里折行、需要时从字中间断，
/// 标题不让位也不被挤成一列。
pub(in crate::view) fn value_row(title: String, value: String) -> SettingsRow<'static> {
    framed(value_line(title, value))
}

/// 值还在统计、数字还会涨（文件夹里面还没数完）：[`value_row`] 最右边加一个转圈，
/// 免得把数到一半的数当成结果。数完换回 [`value_row`]。
pub(in crate::view) fn counting_value_row(title: String, value: String) -> SettingsRow<'static> {
    framed(value_line(title, value).push(spinner(CAPTION_SIZE)))
}

/// 用量行（磁盘空间）：和 [`value_row`] 一样左标题右灰字，下面一条 0～1 的用量条。
pub(in crate::view) fn meter_row(
    title: String,
    value: String,
    fraction: f32,
) -> SettingsRow<'static> {
    framed(
        column![value_line(title, value), progress_bar(0.0..=1.0, fraction),]
            .spacing(8)
            .padding(Padding::default().top(4.0).bottom(4.0)),
    )
}

fn value_line(title: String, value: String) -> Row<'static, Message> {
    row![
        readable_text(title).wrapping(Wrapping::None),
        readable_text(value)
            .size(CAPTION_SIZE)
            .width(Length::Fill)
            .align_x(Horizontal::Right)
            .wrapping(Wrapping::WordOrGlyph)
            .style(|theme: &Theme| iced::widget::text::Style {
                color: Some(muted_text_color(theme)),
            }),
    ]
    .spacing(ROW_CONTENT_SPACING)
    .align_y(Alignment::Center)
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

/// 整行一段说明：空状态、加载中、出错原因。
pub(in crate::view) fn notice_row(note: RowNote) -> SettingsRow<'static> {
    let text = match note {
        RowNote::Hint(text) => readable_text(text)
            .width(Length::Fill)
            .style(|theme: &Theme| iced::widget::text::Style {
                color: Some(muted_text_color(theme)),
            }),
        RowNote::Error(text) => readable_text(text).width(Length::Fill).style(error_text),
    };
    framed(text)
}

/// 自带布局的内容（草图定稿的编辑器、配色网格）：只套统一的行内边距。
pub(in crate::view) fn custom_row<'a>(content: impl Into<Element<'a, Message>>) -> SettingsRow<'a> {
    framed(content)
}

fn labels(title: String, note: Option<RowNote>) -> Column<'static, Message> {
    let mut labels = column![readable_text(title).width(Length::Fill)]
        .spacing(LABEL_SPACING)
        .width(Length::Fill);
    if let Some(note) = note {
        labels = labels.push(note_text(note));
    }
    labels
}

fn note_text(note: RowNote) -> Element<'static, Message> {
    match note {
        RowNote::Hint(text) => caption(text, muted_text_color),
        RowNote::Error(text) => readable_text(text)
            .size(CAPTION_SIZE)
            .width(Length::Fill)
            .style(error_text)
            .into(),
    }
}

fn caption(text: String, color: fn(&Theme) -> iced::Color) -> Element<'static, Message> {
    readable_text(text)
        .size(CAPTION_SIZE)
        .style(move |theme: &Theme| iced::widget::text::Style {
            color: Some(color(theme)),
        })
        .into()
}

fn error_text(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(ui_colors(theme).error),
    }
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
    styled_button_row(content, Some(message), card_row_button_style())
}

fn styled_button_row<'a>(
    content: impl Into<Element<'a, Message>>,
    message: Option<Message>,
    style: fn(&Theme, button::Status) -> button::Style,
) -> SettingsRow<'a> {
    SettingsRow(
        button(with_min_height(content))
            .on_press_maybe(message)
            .padding([ROW_PADDING_Y, ROW_PADDING_X])
            .width(Length::Fill)
            .style(style)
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
