//! 解锁加密分区的框。

use bennu_sidebar::{EncryptedUnlock, Passphrase};
use iced::{Element, Length};

use super::dialog::{self, Dialog};
use crate::app::encrypted_unlock::EncryptedUnlockMessage;
use crate::model::Message;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::{check_box, normal_button, suggested_button, text_field};

pub(super) fn encrypted_unlock_panel(unlock: &EncryptedUnlock) -> Element<'_, Message> {
    let mut passphrase = text_field(&tr!("Password"), unlock.passphrase().as_str())
        .secure(true)
        .width(Length::Fill);
    let mut remember = check_box(unlock.remembers()).label(tr!("Remember password"));
    if !unlock.is_unlocking() {
        passphrase = passphrase
            .on_input(|text| {
                Message::EncryptedUnlock(EncryptedUnlockMessage::PassphraseChanged(
                    Passphrase::new(text),
                ))
            })
            .on_submit(Message::EncryptedUnlock(EncryptedUnlockMessage::Submitted));
        remember = remember.on_toggle(|remember| {
            Message::EncryptedUnlock(EncryptedUnlockMessage::RememberToggled(remember))
        });
    }
    let mut body = dialog::fields(vec![
        dialog::hint(tr!(
            "This drive is encrypted. Enter its password to unlock it."
        )),
        dialog::field(tr!("Password"), passphrase),
        remember.into(),
    ]);
    if let Some(problem) = unlock.problem() {
        body = body.push(dialog::error(problem.to_owned()));
    }
    Dialog::new(unlock.title(), body)
        .actions(encrypted_unlock_actions(unlock))
        .into()
}

fn encrypted_unlock_actions(unlock: &EncryptedUnlock) -> Vec<Element<'_, Message>> {
    let submit = if unlock.is_unlocking() {
        suggested_button(readable_text(tr!("Unlocking...")))
    } else if unlock.can_submit() {
        suggested_button(readable_text(tr!("Unlock")))
            .on_press(Message::EncryptedUnlock(EncryptedUnlockMessage::Submitted))
    } else {
        suggested_button(readable_text(tr!("Unlock")))
    };
    vec![
        normal_button(readable_text(tr!("Cancel")))
            .on_press(Message::DismissFloating)
            .into(),
        submit.into(),
    ]
}
