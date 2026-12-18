//! LocalSend 要先答的：别人要发文件来（收不收），别人发来一段文字（看、复制、打开链接）。

use bennu_localization::format_file_size;
use file_core::FileKind;
use tondo_ui::{
    button, checkbox, column, fill, row, scroll, space, text, Align, Element, TextSize, Tone,
};

use super::dialogs::actions;
use super::MainShell;
use crate::app::transfer::{
    incoming_entries, message_link, IncomingEntry, IncomingMessage, IncomingTransferConfirmation,
    MessageTitle, TransferMessage,
};
use crate::model::Message;
use crate::view::incoming_entry_icon;

/// 文件清单、文字最多这么高，再多就在里面滚。
const LIST_HEIGHT: f32 = 160.0;
const TEXT_HEIGHT: f32 = 240.0;
const ENTRY_ICON: f32 = 20.0;

/// 不是收藏的设备发来文件：谁、发什么、要不要加进收藏；收还是不收。
pub(super) fn incoming_transfer(
    shell: &MainShell,
    incoming: &IncomingTransferConfirmation,
) -> Element<MainShell> {
    let browser = &shell.browser;
    let icons = browser.user_config().file_icon_style;
    let entries = incoming_entries(&incoming.files)
        .into_iter()
        .map(|entry| {
            let (kind, name, size) = match entry {
                IncomingEntry::Folder { name, files, bytes } => (
                    FileKind::Directory,
                    name,
                    tr!("%1 file(s) · %2", files, format_file_size(bytes)),
                ),
                IncomingEntry::File { name, bytes } => {
                    (FileKind::File, name, format_file_size(bytes))
                }
            };
            let icon = incoming_entry_icon(icons, kind, &name);
            row![
                shell
                    .pictures
                    .entry_icon(icon, browser.is_dark(), ENTRY_ICON),
                text(name).width(fill()),
                text(size).size(TextSize::Caption).tone(Tone::Muted),
            ]
            .gap(8.0)
            .align(Align::Center)
            .into()
        })
        .collect();
    let mut body = vec![
        Element::from(text(tr!("Incoming files")).size(TextSize::Title)),
        text(tr!(
            "%1 wants to send %2 item(s)",
            incoming.device.alias,
            incoming.files.len()
        ))
        .tone(Tone::Muted)
        .into(),
        scroll(tondo_ui::column(entries).gap(4.0))
            .height(LIST_HEIGHT)
            .into(),
    ];
    // 明文设备的身份是自报的，收藏不了。
    if incoming.device.is_certified() {
        body.push(
            checkbox(tr!("Add to favorites"), incoming.add_to_favorites)
                .on_toggle(|shell: &mut MainShell, add| {
                    shell.dispatch(Message::Transfer(
                        TransferMessage::IncomingAddToFavoritesToggled(add),
                    ));
                })
                .into(),
        );
    }
    let answer = |accept: bool| {
        move |shell: &mut MainShell| {
            shell.dispatch(Message::Transfer(TransferMessage::IncomingConfirmed {
                accept,
            }));
        }
    };
    body.push(space(0, 4).into());
    body.push(actions(vec![
        button(tr!("Decline"))
            .plain()
            .on_press(answer(false))
            .into(),
        button(tr!("Accept"))
            .primary()
            .on_press(answer(true))
            .into(),
    ]));
    tondo_ui::column(body).gap(10.0).into()
}

/// 收到（或者从记录里再打开）的一段文字；后面还排着几条。文字是对方的原话，不翻译。
pub(super) fn incoming_message(message: &IncomingMessage, queued: usize) -> Element<MainShell> {
    let send = |message: TransferMessage| {
        move |shell: &mut MainShell| shell.dispatch(Message::Transfer(message.clone()))
    };
    let title = match &message.title {
        MessageTitle::Received(alias) => tr!("%1 sent a message", alias),
        MessageTitle::Sent(alias) => tr!("Message to %1", alias),
    };
    let copy = match message.copied {
        true => tr!("Copied"),
        false => tr!("Copy"),
    };
    let mut buttons = vec![Element::from(
        button(copy)
            .plain()
            .on_press(send(TransferMessage::IncomingMessageCopied)),
    )];
    if message_link(&message.text).is_some() {
        buttons.push(
            button(tr!("Open link"))
                .plain()
                .on_press(send(TransferMessage::IncomingMessageLinkOpened))
                .into(),
        );
    }
    buttons.push(
        button(tr!("Close"))
            .primary()
            .on_press(send(TransferMessage::IncomingMessageClosed))
            .into(),
    );
    let mut body = vec![
        Element::from(text(title).size(TextSize::Title)),
        scroll(tondo_ui::paragraph(message.text.clone()))
            .height(TEXT_HEIGHT)
            .into(),
    ];
    if queued > 0 {
        body.push(
            text(tr!("%1 more", queued))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
        );
    }
    body.push(space(0, 4).into());
    body.push(actions(buttons));
    column(body).gap(10.0).into()
}
