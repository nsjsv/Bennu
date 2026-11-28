//! 编辑标签对话框：现有的标签一行一个（圆点、名字、部分有的写明、去掉），点圆点换颜色；
//! 输入框加新标签，框前的圆点先挑好它的颜色，下面是已知标签的补全。改动「完成」时一次写进
//! 全部文件。

use iced::widget::{button, container, row, Column, Row, Space};
use iced::{Alignment, Element, Length};

use super::dialog::{self, Dialog};
use super::{themed_icon, IconTone, MENU_ICON_SIZE};
use crate::app::tags::{
    tag_editor_input_id, EditorColorTarget, TagEditorState, TagMessage, TagPresence,
};
use crate::appearance::{context_menu_item_button_style, muted_text_color};
use crate::model::Message;
use crate::tags::tag_dot;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{icon_button, normal_button, suggested_button, text_field};
use bennu_theme::icons::IconSymbol;
use bennu_theme::typography::CAPTION_SIZE;
use file_core::{Tag, TagColor};

const ROW_HEIGHT: f32 = 28.0;

pub(super) fn tag_editor_panel(editor: &TagEditorState) -> Element<'_, Message> {
    let shown = editor.shown();
    let mut list = Column::new().spacing(2).width(Length::Fill);
    match &shown {
        None => list = list.push(dialog::hint(tr!("Reading tags..."))),
        Some(shown) if shown.none_can_hold_tags() => {
            list = list.push(dialog::error(tr!("This location can't store tags")));
        }
        Some(shown) if shown.counts.is_empty() => {
            list = list.push(dialog::hint(tr!("No tags yet")));
        }
        Some(shown) => {
            for (tag, presence) in shown.rows() {
                list = list.push(tag_row(tag, presence));
                let target = EditorColorTarget::Tag(tag.clone());
                if editor.colors_open_at(&target) {
                    list = list.push(color_choices(tag.color, target));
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
    let typed_color = editor.typed_tag_color();
    let mut adding = Column::new().spacing(6).width(Length::Fill).push(
        row![
            color_dot_button(typed_color, EditorColorTarget::Typed),
            input
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    );
    if editor.colors_open_at(&EditorColorTarget::Typed) {
        adding = adding.push(color_choices(typed_color, EditorColorTarget::Typed));
    }
    if let Some(problem) = &editor.input_error {
        adding = adding.push(dialog::error(problem.clone()));
    }
    let suggestions = editor.suggestions();
    if !suggestions.is_empty() {
        adding = adding.push(
            Row::with_children(suggestions.into_iter().map(|tag| {
                button(
                    row![
                        tag_dot(tag.color),
                        readable_text(tag.name.as_str().to_owned()).size(CAPTION_SIZE),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .on_press(Message::Tags(TagMessage::EditorSuggestionChosen(
                    tag.clone(),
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
    let can_confirm = shown
        .as_ref()
        .is_some_and(|shown| !shown.none_can_hold_tags());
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

fn tag_row<'a>(tag: &Tag, presence: TagPresence) -> Element<'a, Message> {
    let dot = color_dot_button(tag.color, EditorColorTarget::Tag(tag.clone()));
    let mut line = row![
        dot,
        readable_text(tag.name.as_str().to_owned()).width(Length::Fill)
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

/// 标签行和输入框前的圆点：点开下面摆出七种颜色。
fn color_dot_button<'a>(color: TagColor, target: EditorColorTarget) -> Element<'a, Message> {
    button(
        container(tag_dot(color))
            .width(Length::Fixed(MENU_ICON_SIZE))
            .center_x(Length::Fixed(MENU_ICON_SIZE)),
    )
    .on_press(Message::Tags(TagMessage::EditorColorsToggled(target)))
    .padding(4)
    .style(context_menu_item_button_style())
    .into()
}

/// 点了圆点：那一行下面摆出七种颜色。
fn color_choices<'a>(current: TagColor, target: EditorColorTarget) -> Element<'a, Message> {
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
                target.clone(),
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
