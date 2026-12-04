//! 卡片行的骨架：每种行一个函数，统一内边距、最矮高度、标题与附注的排法。
//! 行的种类是不同概念（开关、输入、跳转……），所以拆成不同函数，不用种类参数。

use std::borrow::Borrow;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, row, Column, Row, Space};
use iced::{Alignment, Element, Length, Padding, Theme};

use crate::model::Message;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{
    destructive_button_style, icon_button, on_escape, progress_bar, segmented_choice, switch,
    text_field, Dropdown, SegmentedChoice,
};
use bennu_theme::icons::{rotated_chevron_right_view, themed_icon, IconSymbol, IconTone};
use bennu_theme::metrics::{ROW_MIN_HEIGHT, ROW_PADDING_X, ROW_PADDING_Y};
use bennu_theme::typography::CAPTION_SIZE;
use bennu_theme::ui_colors;

use super::beside_or_below::beside_or_below;
use super::{card_row_button_style, RowNote, SettingsRow};
use crate::appearance::muted_text_color;

const ROW_ICON_SIZE: f32 = 14.0;
pub(super) const LABEL_SPACING: f32 = 2.0;
pub(super) const ROW_CONTENT_SPACING: f32 = 12.0;

/// 行右边控件槽的上限宽度：下拉框、短值输入框不比它宽，宽窗口里右边缘对齐。
pub(in crate::view) const VALUE_CONTROL_MAX_WIDTH: f32 = 220.0;
/// 标题列和控件槽按 3:2 分行宽。控件写死宽度时，窄窗口（平铺窗口管理器）里标题被挤成
/// 一字一行；按比例分，两边一起缩，标题始终留六成。
const TITLE_PORTION: u16 = 3;
const VALUE_PORTION: u16 = 2;

/// 输入行：草稿和已保存值不同时框右边出现 ✓。
/// 点别处草稿保留；在输入框里按 Esc 恢复成已保存的值。
pub(in crate::view) struct EntryRow<'a> {
    pub(in crate::view) title: String,
    /// 已生效的值；“添加”一类的输入行是空串。
    pub(in crate::view) saved: String,
    pub(in crate::view) draft: &'a str,
    pub(in crate::view) placeholder: String,
    pub(in crate::view) on_input: Box<dyn Fn(String) -> Message + 'a>,
    pub(in crate::view) submit: Message,
    pub(in crate::view) note: Option<RowNote>,
    /// 值后面的单位（“MiB”）。
    pub(in crate::view) unit: Option<String>,
    /// 最右边的图标按钮（删除、选择目录）。
    pub(in crate::view) trailing: Vec<Element<'a, Message>>,
}

pub(in crate::view) fn switch_row(
    title: String,
    note: Option<RowNote>,
    is_on: bool,
    message: Message,
) -> SettingsRow<'static> {
    clickable(
        row![labels(title, note), switch(is_on)]
            .spacing(ROW_CONTENT_SPACING)
            .align_y(Alignment::Center),
        message,
    )
}

/// 右边放一个按自身宽度的控件（按钮、图标按钮）的行。下拉框用 [`dropdown_row`]。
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

/// 几个短选项：分段按钮按文字宽放在标题右边。选项字长的用 [`dropdown_row`]。
pub(in crate::view) fn choice_row(
    title: String,
    note: Option<RowNote>,
    choices: Vec<SegmentedChoice<Message>>,
) -> SettingsRow<'static> {
    wide_control_row(
        readable_text(title),
        note.map(note_text),
        segmented_choice(choices),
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

/// 下拉框放在标题右边的控件槽里；宽度只由控件槽决定，调用方不设。
pub(in crate::view) fn dropdown_row<'a, T, L, V>(
    title: String,
    note: Option<RowNote>,
    dropdown: Dropdown<'a, T, L, V, Message>,
) -> SettingsRow<'a>
where
    T: ToString + PartialEq + Clone + 'a,
    L: Borrow<[T]> + 'a,
    V: Borrow<T> + 'a,
{
    framed(with_value_slot(
        labels(title, note),
        dropdown.width(Length::Fill),
    ))
}

/// 短值（端口、名字、大小）的输入行：输入框在标题右边的控件槽里。
pub(in crate::view) fn entry_row(entry: EntryRow<'_>) -> SettingsRow<'_> {
    let (labels, field_line) = entry_parts(entry);
    framed(with_value_slot(labels, field_line))
}

/// 路径的输入行：路径长，输入框在标题下面占整行（框的左边缘与标题对齐）。
pub(in crate::view) fn path_entry_row(entry: EntryRow<'_>) -> SettingsRow<'_> {
    let (labels, field_line) = entry_parts(entry);
    framed(
        column![labels, field_line]
            .spacing(6)
            .padding(Padding::default().top(4.0).bottom(4.0)),
    )
}

/// 拆成标题（含附注）和输入框那一行；单位、✓、图标按钮跟在框后面，与框对齐。
fn entry_parts(entry: EntryRow<'_>) -> (Column<'static, Message>, Row<'_, Message>) {
    let EntryRow {
        title,
        saved,
        draft,
        placeholder,
        on_input,
        submit,
        note,
        unit,
        trailing,
    } = entry;
    let dirty = entry_is_dirty(&saved, draft);
    let revert = on_input(saved);
    let field = text_field(&placeholder, draft)
        .on_input(on_input)
        .on_submit(submit.clone())
        .width(Length::Fill);

    let mut field_line = Row::new()
        .push(on_escape(field, revert))
        .spacing(6)
        .align_y(Alignment::Center);
    if let Some(unit) = unit {
        field_line = field_line.push(caption(unit, muted_text_color));
    }
    if dirty {
        field_line = field_line.push(save_button(submit));
    }
    for element in trailing {
        field_line = field_line.push(element);
    }
    (labels(title, note), field_line)
}

/// 左边标题，右边控件槽：槽里的控件靠右、最宽 [`VALUE_CONTROL_MAX_WIDTH`]。
fn with_value_slot<'a>(
    labels: Column<'a, Message>,
    control: impl Into<Element<'a, Message>>,
) -> Row<'a, Message> {
    row![
        labels.width(Length::FillPortion(TITLE_PORTION)),
        container(container(control).max_width(VALUE_CONTROL_MAX_WIDTH))
            .width(Length::FillPortion(VALUE_PORTION))
            .align_x(Horizontal::Right),
    ]
    .spacing(ROW_CONTENT_SPACING)
    .align_y(Alignment::Center)
}

/// 表单里的输入行：上面小字标题，下面是输入框，再下面是附注（错误、展开后的预览）。
/// 和 [`entry_row`] 不同，没有单独的 ✓：表单整页一起保存。
pub(in crate::view) fn field_row<'a>(
    title: String,
    field: impl Into<Element<'a, Message>>,
    note: Option<RowNote>,
) -> SettingsRow<'a> {
    let mut value = column![caption(title, muted_text_color), field.into()]
        .spacing(4)
        .width(Length::Fill);
    if let Some(note) = note {
        value = value.push(note_text(note));
    }
    framed(value)
}

pub(in crate::view) fn navigation_row(
    title: String,
    note: Option<RowNote>,
    message: Message,
) -> SettingsRow<'static> {
    trailing_icon_row(title, note, IconSymbol::ChevronRight, message)
}

/// 打开外部链接的行。
pub(in crate::view) fn link_row(
    title: String,
    note: Option<RowNote>,
    message: Message,
) -> SettingsRow<'static> {
    trailing_icon_row(title, note, IconSymbol::Link, message)
}

/// 把一段文字复制到剪贴板的行：右边是复制图标。
pub(in crate::view) fn copy_row(
    title: String,
    note: Option<RowNote>,
    message: Message,
) -> SettingsRow<'static> {
    trailing_icon_row(title, note, IconSymbol::Copy, message)
}

/// 整行就是一个按钮；`None` = 暂时不可点（比如操作正在进行）。
pub(in crate::view) fn action_row(
    title: String,
    note: Option<RowNote>,
    message: Option<Message>,
) -> SettingsRow<'static> {
    styled_button_row(labels(title, note), message, card_row_button_style())
}

/// 二次确认态的危险操作：整行红底。
pub(in crate::view) fn destructive_action_row(
    title: String,
    note: Option<RowNote>,
    message: Option<Message>,
) -> SettingsRow<'static> {
    styled_button_row(labels(title, note), message, destructive_button_style)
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

/// 可折叠的行：头部整行可点；折叠时头部右边是摘要，展开时下面是内容。
pub(in crate::view) fn expander_row<'a>(
    title: String,
    summary: impl Into<Element<'a, Message>>,
    toggle: Message,
    body: Option<Element<'a, Message>>,
) -> SettingsRow<'a> {
    let Some(body) = body else {
        return expander_header(title, Some(summary.into()), toggle);
    };
    let SettingsRow(header) = expander_header(title, None, toggle);
    SettingsRow(
        column![
            header,
            container(body)
                .padding(Padding {
                    top: 0.0,
                    right: ROW_PADDING_X,
                    bottom: ROW_PADDING_Y * 2.0,
                    left: ROW_PADDING_X,
                })
                .width(Length::Fill),
        ]
        .into(),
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

fn save_button(submit: Message) -> Element<'static, Message> {
    icon_button(themed_icon(
        IconSymbol::Check,
        IconTone::Normal,
        ROW_ICON_SIZE,
    ))
    .on_press(submit)
    .into()
}

fn trailing_icon_row(
    title: String,
    note: Option<RowNote>,
    icon: IconSymbol,
    message: Message,
) -> SettingsRow<'static> {
    clickable(
        row![
            labels(title, note),
            themed_icon(icon, IconTone::Normal, ROW_ICON_SIZE),
        ]
        .spacing(ROW_CONTENT_SPACING)
        .align_y(Alignment::Center),
        message,
    )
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

/// 草稿和已保存值不同才算“没保存”。
fn entry_is_dirty(saved: &str, draft: &str) -> bool {
    saved != draft
}

#[cfg(test)]
mod tests {
    use super::{entry_is_dirty, row_height_strut};
    use iced::advanced::Widget;

    #[test]
    fn row_height_strut_survives_row_push() {
        let strut = row_height_strut();
        let hint = Widget::<crate::model::Message, iced::Theme, iced::Renderer>::size_hint(&strut);
        assert!(!hint.is_void(), "iced Row drops void children");
    }

    #[test]
    fn untouched_entry_is_clean() {
        assert!(!entry_is_dirty("53317", "53317"));
        assert!(!entry_is_dirty("", ""));
    }

    #[test]
    fn edited_entry_is_dirty_until_it_matches_again() {
        assert!(entry_is_dirty("53317", "5331"));
        assert!(entry_is_dirty("", "/data"));
    }
}
