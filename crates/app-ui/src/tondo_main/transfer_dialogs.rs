//! LocalSend 要先答的：别人要发文件来（收不收），别人发来一段文字（看、复制、打开链接）。

use std::sync::Arc;

use bennu_localization::format_file_size;
use file_core::FileKind;
use tondo_ui::{
    button, checkbox, column, fill, gathering, list, paragraph, row, scroll, space, swap, text,
    Align, Element, TextSize, Tone,
};

use super::dialogs::actions;
use super::MainShell;
use crate::app::transfer::{
    message_link, IncomingEntry, IncomingMessage, IncomingStep, IncomingTransferConfirmation,
    MessageTitle, SenderTrust, TransferMessage,
};
use crate::model::Message;
use crate::verification_view::verification_view;
use crate::view::incoming_entry_icon;

/// 文件清单、文字最多这么高，再多就在里面滚。
const LIST_HEIGHT: f32 = 160.0;
const TEXT_HEIGHT: f32 = 240.0;
const ENTRY_ICON: f32 = 20.0;
const ENTRY_HEIGHT: f32 = 24.0;

/// 不是收藏的设备发来文件。两步换着显示：发什么、对照验证。
pub(super) fn incoming_transfer(
    shell: &MainShell,
    incoming: &IncomingTransferConfirmation,
) -> Element<MainShell> {
    let step = match incoming.step {
        IncomingStep::Request => request_step(shell, incoming),
        IncomingStep::Verify => verify_step(shell, incoming),
    };
    swap(step.key((&incoming.session_id, incoming.step)))
        .fading_in()
        .into()
}

fn send(message: TransferMessage) -> impl Fn(&mut MainShell) + 'static {
    move |shell: &mut MainShell| shell.dispatch(Message::Transfer(message.clone()))
}

fn answer(incoming: &IncomingTransferConfirmation, accept: bool) -> TransferMessage {
    TransferMessage::IncomingConfirmed {
        session_id: incoming.session_id.clone(),
        accept,
    }
}

/// 验证过没有：指纹变了、无法验证都照实说。
fn trust_line(trust: SenderTrust) -> Option<Element<MainShell>> {
    let (words, tone) = match trust {
        SenderTrust::Verified => (tr!("Verified device"), Tone::Accent),
        SenderTrust::FingerprintChanged => (
            tr!("Fingerprint differs from the one you verified."),
            Tone::Danger,
        ),
        SenderTrust::Unverifiable => (
            tr!("Cannot be verified: this device has encryption turned off."),
            Tone::Muted,
        ),
        SenderTrust::NotVerified => return None,
    };
    let line = paragraph(words).tone(tone);
    Some(Element::from(line).key("验证状态"))
}

/// 对照两边的图标或字：一样才接收。
fn verify_step(shell: &MainShell, incoming: &IncomingTransferConfirmation) -> Element<MainShell> {
    let trust = shell.browser.sender_trust(&incoming.device);
    let verification = incoming
        .verification
        .as_ref()
        .expect("能对照才进得了这一步");
    let mut who = incoming.device.alias.clone();
    if let Some(address) = incoming.device.address {
        who = format!("{who} · {address}");
    }
    let mut body = vec![
        Element::from(text(tr!("Verify this device")).size(TextSize::Title)),
        text(who).tone(Tone::Muted).into(),
    ];
    body.extend(trust_line(trust));
    body.push(verification_view(
        &shell.pictures.verification,
        verification,
        shell.browser.verification_look,
        |shell: &mut MainShell, look| {
            shell.dispatch(Message::Transfer(TransferMessage::VerificationLookSelected(look)));
        },
    ));
    body.push(
        paragraph(tr!(
            "On the other device open Verify. Accept only if both show exactly the same."
        ))
        .tone(Tone::Muted)
        .into(),
    );
    let mut buttons = vec![Element::from(button(tr!("Back")).plain().on_press(send(
        TransferMessage::IncomingStepSelected(IncomingStep::Request),
    )))];
    if trust == SenderTrust::Verified {
        let forget = TransferMessage::VerificationForgotten(incoming.device.fingerprint.clone());
        buttons.push(
            button(tr!("Forget verification"))
                .plain()
                .on_press(send(forget))
                .into(),
        );
    }
    buttons.push(
        button(tr!("Decline"))
            .plain()
            .on_press(send(answer(incoming, false)))
            .into(),
    );
    buttons.push(
        button(tr!("They match, accept"))
            .primary()
            .on_press(send(TransferMessage::IncomingVerifiedAccepted {
                session_id: incoming.session_id.clone(),
            }))
            .into(),
    );
    body.push(space(0, 4).into());
    body.push(actions(buttons));
    gathering(body).gap(10.0).into()
}

/// 谁、发什么、要不要加进收藏；收还是不收。
fn request_step(shell: &MainShell, incoming: &IncomingTransferConfirmation) -> Element<MainShell> {
    let browser = &shell.browser;
    let mut body = vec![
        Element::from(text(tr!("Incoming files")).size(TextSize::Title)),
        text(tr!(
            "%1 wants to send %2 item(s)",
            incoming.device.alias,
            incoming.file_count
        ))
        .tone(Tone::Muted)
        .into(),
        incoming_list(incoming),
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
    body.extend(trust_line(browser.sender_trust(&incoming.device)));
    body.push(space(0, 4).into());
    let mut buttons = Vec::new();
    if incoming.verification.is_some() {
        buttons.push(
            button(tr!("Verify device"))
                .plain()
                .on_press(send(TransferMessage::IncomingStepSelected(
                    IncomingStep::Verify,
                )))
                .into(),
        );
    }
    buttons.push(
        button(tr!("Decline"))
            .plain()
            .on_press(send(answer(incoming, false)))
            .into(),
    );
    buttons.push(
        button(tr!("Accept"))
            .primary()
            .on_press(send(answer(incoming, true)))
            .into(),
    );
    body.push(actions(buttons));
    gathering(body).gap(10.0).into()
}

fn incoming_list(incoming: &IncomingTransferConfirmation) -> Element<MainShell> {
    let entries = Arc::clone(&incoming.entries);
    list(entries.len(), ENTRY_HEIGHT, move |shell: &MainShell, index| {
        let (kind, name, size) = match &entries[index] {
            IncomingEntry::Folder { name, files, bytes } => (
                FileKind::Directory,
                name,
                tr!("%1 file(s) · %2", files, format_file_size(*bytes)),
            ),
            IncomingEntry::File { name, bytes } => (FileKind::File, name, format_file_size(*bytes)),
        };
        let icons = shell.browser.user_config().file_icon_style;
        let icon = incoming_entry_icon(icons, kind, name);
        row![
            shell
                .pictures
                .entry_icon(icon, shell.browser.is_dark(), ENTRY_ICON),
            text(name.clone()).width(fill()),
            text(size).size(TextSize::Caption).tone(Tone::Muted),
        ]
        .gap(8.0)
        .align(Align::Center)
        .height(fill())
        .into()
    })
    .height(LIST_HEIGHT)
    .into()
}

/// 收到（或者从记录里再打开）的一段文字；后面还排着几条。文字是对方的原话，不翻译。
pub(super) fn incoming_message(message: &IncomingMessage, queued: usize) -> Element<MainShell> {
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
        scroll(paragraph(message.text.clone()))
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
