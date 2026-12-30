//! 框里画的 [`IncomingQuestion`]：别人要发文件来（收不收），别人发来一段文字（看、复制、打开链接）。主窗口和各个小窗口
//! 共用，哪个窗口画由它们自己定。

use std::sync::Arc;

use bennu_localization::format_file_size;
use bennu_tondo::Pictures;
use file_core::FileKind;
use tondo_ui::{
    button, checkbox, column, fill, gathering, list, paragraph, row, scroll, space, swap, text,
    Align, Element, Length, TextSize, Tone,
};

use crate::app::transfer::{
    message_link, IncomingEntry, IncomingQuestion, IncomingStep, MessageTitle, OfferedFiles,
    ReceivedText, SenderTrust, TransferMessage,
};
use crate::dialog_parts::{actions, hint};
use crate::formatting::format_middle_ellipsized_text;
use crate::model::Message;
use crate::verification_view::verification_view;
use crate::view::incoming_entry_icon;

/// 文件清单、文字最多这么高，再多就在里面滚。
const LIST_HEIGHT: f32 = 160.0;
const TEXT_HEIGHT: f32 = 240.0;
pub(crate) const QUESTION_WIDTH: f32 = 440.0;
const SENDER_NAME_MAX_CHARS: usize = 40;
const ENTRY_ICON: f32 = 20.0;
const ENTRY_HEIGHT: f32 = 24.0;

/// 画这个框的窗口。
pub(crate) trait QuestionHost: Sized + 'static {
    fn pictures(&self) -> &Pictures;
    fn answer_question(&mut self, answer: Message);
}

pub(crate) fn incoming_question<H: QuestionHost>(
    host: &H,
    question: &IncomingQuestion,
) -> Element<H> {
    match question {
        IncomingQuestion::Files(offered) => {
            let step = match offered.step {
                IncomingStep::Request => request_step(offered),
                IncomingStep::Verify => verify_step(host, offered),
            };
            swap(step.key((&offered.session_id, offered.step)))
                .fading_in()
                .into()
        }
        IncomingQuestion::Message(received) => received_text(received),
    }
}

fn send<H: QuestionHost>(message: TransferMessage) -> impl Fn(&mut H) + 'static {
    move |host: &mut H| host.answer_question(Message::Transfer(message.clone()))
}

fn answer(offered: &OfferedFiles, accept: bool) -> TransferMessage {
    TransferMessage::IncomingConfirmed {
        session_id: offered.session_id.clone(),
        accept,
    }
}

/// 名字是对方自报的，多长都有可能：长了省略中间，后面的地址、几个文件看得到。
fn sender_name(offered: &OfferedFiles) -> String {
    format_middle_ellipsized_text(&offered.device.alias, SENDER_NAME_MAX_CHARS)
}

/// 对照那一步：验证过的能在这里取消。
fn verified_line<H: QuestionHost>(offered: &OfferedFiles) -> Option<Element<H>> {
    let line = trust_line(offered.trust)?;
    if offered.trust != SenderTrust::Verified {
        return Some(line);
    }
    let forget = TransferMessage::VerificationForgotten(offered.device.fingerprint.clone());
    let forget = button(tr!("Forget verification"))
        .plain()
        .on_press(send(forget));
    Some(row![line, forget].gap(8.0).align(Align::Center).into())
}

/// 验证过没有：指纹变了、无法验证都照实说。
fn trust_line<H: 'static>(trust: SenderTrust) -> Option<Element<H>> {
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
fn verify_step<H: QuestionHost>(host: &H, offered: &OfferedFiles) -> Element<H> {
    let verification = offered.verification.as_ref().expect("能对照才进得了这一步");
    let mut who = sender_name(offered);
    if let Some(address) = offered.device.address {
        who = format!("{who} · {address}");
    }
    let mut body = vec![hint(who)];
    body.extend(verified_line(offered));
    body.push(verification_view(
        &host.pictures().verification,
        verification,
        offered.look,
        |host: &mut H, look| {
            host.answer_question(Message::Transfer(
                TransferMessage::VerificationLookSelected(look),
            ));
        },
    ));
    body.push(
        paragraph(tr!(
            "On the other device open Verify. Accept only if both show exactly the same."
        ))
        .tone(Tone::Muted)
        .into(),
    );
    let buttons = vec![
        button(tr!("Back"))
            .plain()
            .on_press(send(TransferMessage::IncomingStepSelected(
                IncomingStep::Request,
            )))
            .into(),
        button(tr!("Decline"))
            .plain()
            .on_press(send(answer(offered, false)))
            .into(),
        button(tr!("They match, accept"))
            .primary()
            .on_press(send(TransferMessage::IncomingVerifiedAccepted {
                session_id: offered.session_id.clone(),
            }))
            .into(),
    ];
    // 小窗口矮，放不下时滚中间，标题和按钮一直在框里。
    column![
        text(tr!("Verify this device")).size(TextSize::Title),
        scroll(gathering(body).gap(10.0))
            .height(Length::Shrink)
            .flush(),
        space(0, 4),
        actions(buttons),
    ]
    .gap(10.0)
    .height(Length::Shrink)
    .into()
}

/// 谁、发什么、要不要加进收藏；收还是不收。
fn request_step<H: QuestionHost>(offered: &OfferedFiles) -> Element<H> {
    let mut body = vec![
        Element::from(text(tr!("Incoming files")).size(TextSize::Title)),
        hint(tr!(
            "%1 wants to send %2 item(s)",
            sender_name(offered),
            offered.file_count
        )),
        offered_list(offered),
    ];
    // 明文设备的身份是自报的，收藏不了。
    if offered.device.is_certified() {
        body.push(
            checkbox(tr!("Add to favorites"), offered.add_to_favorites)
                .on_toggle(|host: &mut H, add| {
                    host.answer_question(Message::Transfer(
                        TransferMessage::IncomingAddToFavoritesToggled(add),
                    ));
                })
                .into(),
        );
    }
    body.extend(trust_line(offered.trust));
    body.push(space(0, 4).into());
    let mut buttons = Vec::new();
    if offered.verification.is_some() {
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
            .on_press(send(answer(offered, false)))
            .into(),
    );
    buttons.push(
        button(tr!("Accept"))
            .primary()
            .on_press(send(answer(offered, true)))
            .into(),
    );
    body.push(actions(buttons));
    gathering(body).gap(10.0).into()
}

fn offered_list<H: QuestionHost>(offered: &OfferedFiles) -> Element<H> {
    let entries = Arc::clone(&offered.entries);
    let (file_icons, dark) = (offered.file_icons, offered.dark);
    list(entries.len(), ENTRY_HEIGHT, move |host: &H, index| {
        let (kind, name, size) = match &entries[index] {
            IncomingEntry::Folder { name, files, bytes } => (
                FileKind::Directory,
                name,
                tr!("%1 file(s) · %2", files, format_file_size(*bytes)),
            ),
            IncomingEntry::File { name, bytes } => (FileKind::File, name, format_file_size(*bytes)),
        };
        let icon = incoming_entry_icon(file_icons, kind, name);
        row![
            host.pictures().entry_icon(icon, dark, ENTRY_ICON),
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

/// 文字是对方的原话，不翻译。
fn received_text<H: QuestionHost>(message: &ReceivedText) -> Element<H> {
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
        scroll(paragraph(message.text.to_string()))
            .height(TEXT_HEIGHT)
            .into(),
    ];
    if message.queued > 0 {
        body.push(
            text(tr!("%1 more", message.queued))
                .size(TextSize::Caption)
                .tone(Tone::Muted)
                .into(),
        );
    }
    body.push(space(0, 4).into());
    body.push(actions(buttons));
    column(body).gap(10.0).into()
}
