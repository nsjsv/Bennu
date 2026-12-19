//! 文件夹属性里的「样式」：一排色块、一排小图标、封面图。改的是窗口里所有的文件夹（几个一起开属性时
//! 没有「当前」可高亮）。写在文件夹自己的扩展属性里，存不了的盘上说明原因、按钮不能点。

use bennu_localization::tr;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{normal_button, toggle_button_style, tooltip, tooltip_bubble};
use file_core::{FolderEmblem, FolderStyle, FolderStyleEdit, TagColor};
use iced::widget::{button, container, row, Button, Row, Space};
use iced::{Alignment, Element, Length};

use super::super::settings_group::{
    control_row, notice_row, settings_card, wide_control_row, RowNote, SettingsRow,
};
use super::super::{themed_icon, IconTone};
use bennu_preview::folder_looks::{emblem_label, emblem_symbol};
use crate::model::{FilePropertiesMessage, Message};
use crate::tags::{tag_dot, TagColorLook};

const EMBLEM_ICON_SIZE: f32 = 16.0;
const CHOICE_SIZE: f32 = 22.0;

/// 卡片里要显示的：`current` 是单个文件夹时它现在的样式（几个文件夹是 `None`）；`unavailable` 是这个盘
/// 存不了的原因；`failure` 是上一次改没改成的原因。
pub(in crate::view) struct FolderStyleCard<'a> {
    pub(in crate::view) current: Option<&'a FolderStyle>,
    pub(in crate::view) unavailable: Option<String>,
    pub(in crate::view) failure: Option<&'a str>,
}

pub(in crate::view) fn folder_style_card(card: FolderStyleCard<'_>) -> Element<'static, Message> {
    let editable = card.unavailable.is_none();
    let color = card.current.map(|style| style.color);
    let emblem = card.current.map(|style| style.emblem);
    let cover = card.current.map(|style| style.cover.clone());
    let resettable = editable && card.current.is_none_or(|style| !style.is_default());
    let mut rows: Vec<SettingsRow<'static>> = Vec::new();
    if let Some(reason) = card.unavailable {
        rows.push(notice_row(RowNote::Hint(reason)));
    } else if let Some(failure) = card.failure {
        rows.push(notice_row(RowNote::Error(failure.to_owned())));
    }
    rows.extend([
        wide_control_row(
            readable_text(tr!("Color")),
            None,
            color_choices(color, editable),
        ),
        wide_control_row(
            readable_text(tr!("Emblem")),
            None,
            emblem_choices(emblem, editable),
        ),
        cover_row(cover, editable),
        control_row(
            tr!("Reset style"),
            None,
            edit_button(
                normal_button(readable_text(tr!("Reset"))),
                resettable,
                FolderStyleEdit::Clear,
            ),
        ),
    ]);
    settings_card(rows)
}

/// 第一个是默认颜色（跟随主题）。
fn color_choices(current: Option<Option<TagColor>>, editable: bool) -> Element<'static, Message> {
    let default_ring = container(Space::new().width(10).height(10)).style(|theme: &iced::Theme| {
        container::Style {
            border: iced::Border {
                color: bennu_theme::ui_colors(theme).on_surface_variant,
                width: 1.5,
                radius: 5.0.into(),
            },
            ..Default::default()
        }
    });
    let mut choices = vec![choice_button(
        default_ring,
        tr!("Default"),
        current == Some(None),
        editable,
        FolderStyleEdit::Color(None),
    )];
    choices.extend(TagColor::ALL.into_iter().map(|color| {
        choice_button(
            tag_dot(color),
            color.label(),
            current == Some(Some(color)),
            editable,
            FolderStyleEdit::Color(Some(color)),
        )
    }));
    Row::with_children(choices).spacing(2).wrap().into()
}

fn emblem_choices(current: Option<Option<FolderEmblem>>, editable: bool) -> Element<'static, Message> {
    let mut choices = vec![choice_button(
        Space::new().width(EMBLEM_ICON_SIZE).height(EMBLEM_ICON_SIZE),
        tr!("None"),
        current == Some(None),
        editable,
        FolderStyleEdit::Emblem(None),
    )];
    choices.extend(FolderEmblem::ALL.into_iter().map(|emblem| {
        choice_button(
            themed_icon(emblem_symbol(emblem), IconTone::Normal, EMBLEM_ICON_SIZE),
            emblem_label(emblem),
            current == Some(Some(emblem)),
            editable,
            FolderStyleEdit::Emblem(Some(emblem)),
        )
    }));
    Row::with_children(choices).spacing(2).wrap().into()
}

/// 封面：现在用的图片名，「选择…」打开文件选择对话框，「去掉」回到文件夹图标。
fn cover_row(current: Option<Option<std::path::PathBuf>>, editable: bool) -> SettingsRow<'static> {
    let note = match &current {
        Some(Some(cover)) => Some(RowNote::Hint(
            cover
                .file_name()
                .unwrap_or(cover.as_os_str())
                .to_string_lossy()
                .into_owned(),
        )),
        Some(None) => Some(RowNote::Hint(tr!("No cover"))),
        None => None,
    };
    let choose = normal_button(readable_text(tr!("Choose...")));
    let choose = if editable {
        choose.on_press(Message::FileProperties(FilePropertiesMessage::FolderCoverRequested))
    } else {
        choose
    };
    let remove = edit_button(
        normal_button(readable_text(tr!("Remove"))),
        editable && current != Some(None),
        FolderStyleEdit::Cover(None),
    );
    control_row(
        tr!("Cover"),
        note,
        row![choose, remove].spacing(6).align_y(Alignment::Center),
    )
}

fn choice_button<'a>(
    content: impl Into<Element<'a, Message>>,
    label: String,
    chosen: bool,
    editable: bool,
    edit: FolderStyleEdit,
) -> Element<'a, Message> {
    let choice = button(
        container(content)
            .width(Length::Fixed(CHOICE_SIZE))
            .height(Length::Fixed(CHOICE_SIZE))
            .center_x(Length::Fixed(CHOICE_SIZE))
            .center_y(Length::Fixed(CHOICE_SIZE)),
    )
    .padding(3)
    .style(toggle_button_style(chosen));
    let choice = edit_button(choice, editable, edit);
    tooltip(choice, tooltip_bubble(label), iced::widget::tooltip::Position::Top)
}

fn edit_button(button: Button<'_, Message>, enabled: bool, edit: FolderStyleEdit) -> Button<'_, Message> {
    if enabled {
        button.on_press(Message::FileProperties(
            FilePropertiesMessage::FolderStyleEdited(edit),
        ))
    } else {
        button
    }
}
