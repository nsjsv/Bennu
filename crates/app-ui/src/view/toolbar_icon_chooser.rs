//! 编辑工具栏时右键动作、设备打开的「更改图标」页：在面板里换掉项目列表，大小不变。

use iced::widget::{button, container, Row};
use iced::{Border, Element, Length, Theme};

use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{full_name_bubble, normal_button, tooltip};
use bennu_theme::icons::IconTone;
use bennu_theme::metrics::ROW_RADIUS;
use bennu_theme::segmented_buttons::segment_track;
use bennu_theme::ui_colors;

use super::dialog::Dialog;
use super::toolbar::glyph;
use crate::app::toolbar::ToolbarMessage;
use crate::app::toolbar_editing::ToolbarEditingMessage;
use crate::app::toolbar_icons::ToolbarGlyph;
use crate::app::FileBrowser;
use crate::model::Message;
use crate::toolbar::{ToolbarIcon, ToolbarItem, PICKABLE_SYMBOLS};

const CHOICE_SIZE: f32 = 40.0;
const CHOICE_ICON_SIZE: f32 = 20.0;
const CHOICE_SPACING: f32 = 6.0;

/// 第一格是默认图标，换过图片时第二格是那张图，后面是能挑的内置图标；当前用着的那格亮起。
/// 点一格就换上、回到项目列表。
pub(super) fn toolbar_icon_chooser<'a>(
    browser: &FileBrowser,
    item: &ToolbarItem,
    width: f32,
    max_height: f32,
) -> Element<'a, Message> {
    let default = browser.custom_icon_default(item);
    let current = browser.user_config().toolbar_icons.get(item);
    let change = |icon: Option<ToolbarIcon>| {
        editing_message(ToolbarEditingMessage::IconChanged {
            item: item.clone(),
            icon,
        })
    };
    let mut choices: Vec<Element<'a, Message>> = vec![tooltip(
        choice(
            ToolbarGlyph::Symbol(default),
            current.is_none(),
            Some(change(None)),
        ),
        full_name_bubble(tr!("Default Icon")),
        iced::widget::tooltip::Position::Bottom,
    )
    .into()];
    if let Some(ToolbarIcon::Picture(_)) = current {
        choices.push(choice(browser.toolbar_glyph(item, default), true, None));
    }
    choices.extend(PICKABLE_SYMBOLS.iter().map(|(symbol, _)| {
        let icon = ToolbarIcon::Symbol(*symbol);
        let chosen = current == Some(&icon);
        choice(
            ToolbarGlyph::Symbol(*symbol),
            chosen,
            Some(change(Some(icon))),
        )
    }));
    let grid = Row::with_children(choices)
        .spacing(CHOICE_SPACING)
        .wrap()
        .vertical_spacing(CHOICE_SPACING);

    let name = browser
        .toolbar_press(item)
        .map(|press| press.name)
        .unwrap_or_default();
    Dialog::new(tr!("Change Icon"), grid)
        .subtitle(name)
        .leading_action(
            normal_button(readable_text(tr!("Choose Picture…"))).on_press(editing_message(
                ToolbarEditingMessage::PictureRequested(item.clone()),
            )),
        )
        .actions(vec![normal_button(readable_text(tr!("Cancel")))
            .on_press(editing_message(ToolbarEditingMessage::IconChoiceClosed))
            .into()])
        .width(width)
        .fill_height(max_height)
        .into()
}

/// 一格：底槽里一个图标；用着的那格描一圈强调色。`message` 为空的（当前那张图）点了没反应。
fn choice<'a>(icon: ToolbarGlyph, chosen: bool, message: Option<Message>) -> Element<'a, Message> {
    let tone = if chosen {
        IconTone::Selected
    } else {
        IconTone::Normal
    };
    button(container(glyph(icon, tone, CHOICE_ICON_SIZE)).center(Length::Fill))
        .width(Length::Fixed(CHOICE_SIZE))
        .height(Length::Fixed(CHOICE_SIZE))
        .padding(0)
        .style(move |theme: &Theme, status| {
            let track = segment_track(theme);
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: if hovered {
                    Some(iced::Background::Color(iced::Color {
                        a: 0.10,
                        ..ui_colors(theme).on_surface
                    }))
                } else {
                    track.background
                },
                border: Border {
                    color: if chosen {
                        ui_colors(theme).primary
                    } else {
                        iced::Color::TRANSPARENT
                    },
                    width: 1.5,
                    radius: ROW_RADIUS.into(),
                },
                ..button::Style::default()
            }
        })
        .on_press_maybe(message)
        .into()
}

fn editing_message(message: ToolbarEditingMessage) -> Message {
    Message::Toolbar(ToolbarMessage::Editing(message))
}
