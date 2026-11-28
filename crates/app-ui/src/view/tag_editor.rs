//! 编辑标签对话框：现有的标签一行一个（圆点、名字、部分有的写明、去掉），点圆点换颜色；
//! 输入框加新标签，下面是已知标签的补全。改动「完成」时一次写进全部文件。

use iced::widget::{button, container, row, Column, Row, Space};
use iced::{Alignment, Element, Length};

use super::dialog::{self, Dialog};
use super::{themed_icon, IconTone, MENU_ICON_SIZE};
use crate::app::tags::{tag_editor_input_id, TagEditorState, TagMessage, TagPresence};
use crate::appearance::{context_menu_item_button_style, muted_text_color};
use crate::model::Message;
use crate::tags::{tag_dot, TagColor};
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{icon_button, normal_button, suggested_button, text_field};
use bennu_theme::icons::IconSymbol;
use bennu_theme::typography::CAPTION_SIZE;

const ROW_HEIGHT: f32 = 28.0;

pub(super) fn tag_editor_panel(editor: &TagEditorState) -> Element<'_, Message> {
    let tags = editor.tags();
    let mut list = Column::new().spacing(2).width(Length::Fill);
    match &editor.original {
        None => list = list.push(dialog::hint(tr!("Reading tags..."))),
        Some(original) if original.none_can_hold_tags() => {
            list = list.push(dialog::error(tr!("This location can't store tags")));
        }
        Some(_) if tags.is_empty() => list = list.push(dialog::hint(tr!("No tags yet"))),
        Some(_) => {
            for edited in &tags {
                list = list.push(tag_row(editor, &edited.tag, edited.presence));
                if editor
                    .colors_open
                    .as_ref()
                    .is_some_and(|open| open.key() == edited.tag.key())
                {
                    list = list.push(color_choices(editor, &edited.tag));
                }
            }
        }
    }

    let input = text_field(&tr!("Add a tag"), &editor.input)
        .id(tag_editor_input_id())
        .on_input(|input| Message::Tags(TagMessage::EditorInputChanged(input)))
        .on_submit(Message::Tags(TagMessage::EditorTagAdded(
            editor.input.clone(),
        )))
        .width(Length::Fill);
    let mut adding = Column::new().spacing(6).width(Length::Fill).push(input);
    if let Some(problem) = &editor.input_error {
        adding = adding.push(dialog::error(problem.clone()));
    }
    let suggestions = editor.suggestions();
    if !suggestions.is_empty() {
        adding = adding.push(
            Row::with_children(suggestions.into_iter().map(|tag| {
                button(
                    row![
                        tag_dot(editor.colors.color_of(tag)),
                        readable_text(tag.as_str().to_owned()).size(CAPTION_SIZE),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .on_press(Message::Tags(TagMessage::EditorTagAdded(
                    tag.as_str().to_owned(),
                )))
                .style(context_menu_item_button_style())
                .into()
            }))
            .spacing(4)
            .wrap(),
        );
    }

    let subtitle = match editor.targets.as_slice() {
        [single] => dialog::path_name(single),
        targets => tr!("%1 items", targets.len()),
    };
    let can_confirm = editor
        .original
        .as_ref()
        .is_some_and(|original| !original.none_can_hold_tags());
    let confirm = suggested_button(readable_text(tr!("Done")));
    let confirm = if can_confirm {
        confirm.on_press(Message::Tags(TagMessage::EditorConfirmed))
    } else {
        confirm
    };
    Dialog::new(
        tr!("Tags"),
        dialog::fields(vec![list.into(), adding.into()]),
    )
    .subtitle(subtitle)
    .actions(vec![
        normal_button(readable_text(tr!("Cancel")))
            .on_press(Message::DismissFloating)
            .into(),
        confirm.into(),
    ])
    .into()
}

fn tag_row<'a>(
    editor: &TagEditorState,
    tag: &file_core::TagName,
    presence: TagPresence,
) -> Element<'a, Message> {
    let dot = button(
        container(tag_dot(editor.colors.color_of(tag)))
            .width(Length::Fixed(MENU_ICON_SIZE))
            .center_x(Length::Fixed(MENU_ICON_SIZE)),
    )
    .on_press(Message::Tags(TagMessage::EditorColorsToggled(tag.clone())))
    .padding(4)
    .style(context_menu_item_button_style());
    let mut line = row![
        dot,
        readable_text(tag.as_str().to_owned()).width(Length::Fill)
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .height(Length::Fixed(ROW_HEIGHT));
    if presence == TagPresence::Some {
        line = line.push(
            readable_text(tr!("Some items"))
                .size(CAPTION_SIZE)
                .style(|theme| iced::widget::text::Style {
                    color: Some(muted_text_color(theme)),
                }),
        );
    }
    line.push(
        icon_button(themed_icon(
            IconSymbol::Close,
            IconTone::Normal,
            MENU_ICON_SIZE,
        ))
        .on_press(Message::Tags(TagMessage::EditorTagRemoved(tag.clone()))),
    )
    .into()
}

/// 点了圆点：这一行下面摆出七种颜色。
fn color_choices<'a>(editor: &TagEditorState, tag: &file_core::TagName) -> Element<'a, Message> {
    let current = editor.colors.color_of(tag);
    let choices = TagColor::ALL.into_iter().map(|color| {
        // 当前的颜色外面加一圈细边。
        let chosen = color == current;
        let swatch = container(tag_dot(color))
            .padding(2)
            .style(move |theme: &iced::Theme| iced::widget::container::Style {
                border: iced::Border {
                    color: if chosen {
                        bennu_theme::ui_colors(theme).on_surface
                    } else {
                        iced::Color::TRANSPARENT
                    },
                    width: 1.5,
                    radius: (crate::tags::TAG_DOT_SIZE).into(),
                },
                ..Default::default()
            });
        button(swatch)
            .on_press(Message::Tags(TagMessage::EditorColorChosen(
                tag.clone(),
                color,
            )))
            .padding(4)
            .style(context_menu_item_button_style())
            .into()
    });
    row![
        Space::new().width(Length::Fixed(MENU_ICON_SIZE + 14.0)),
        Row::with_children(choices).spacing(2)
    ]
    .align_y(Alignment::Center)
    .into()
}
