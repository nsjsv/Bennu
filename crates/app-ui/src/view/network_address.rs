//! 地址栏里打的网络地址：连接中、要登录、问问题的框。

use iced::{Element, Length};

use super::dialog::{self, Dialog};
use crate::app::network_address::{
    LoginForm, NetworkAddressMessage, NetworkAddressOpen, NetworkAddressStep,
};
use crate::model::Message;
use bennu_preview::panel_text::readable_text;
use bennu_sidebar::Passphrase;
use bennu_theme::controls::{check_box, normal_button, suggested_button, text_field};
use desktop_linux::MountQuestion;

fn send(message: NetworkAddressMessage) -> Message {
    Message::NetworkAddress(message)
}

fn cancel_button() -> Element<'static, Message> {
    normal_button(readable_text(tr!("Cancel")))
        .on_press(Message::DismissFloating)
        .into()
}

pub(super) fn network_address_panel(open: &NetworkAddressOpen) -> Element<'_, Message> {
    let title = tr!("Connect to %1", open.location.label());
    match &open.step {
        NetworkAddressStep::Connecting => Dialog::new(
            title,
            dialog::fields(vec![dialog::hint(tr!(
                "Connecting to %1...",
                open.location.uri
            ))]),
        )
        .actions(vec![cancel_button()])
        .into(),
        NetworkAddressStep::Login(form) => login_panel(title, form),
        NetworkAddressStep::Question(question) => question_panel(title, question),
    }
}

fn login_panel(title: String, form: &LoginForm) -> Element<'_, Message> {
    let mut fields = vec![dialog::hint(form.prompt.message.clone())];
    if form.prompt.needs_username {
        fields.push(dialog::field(
            tr!("Username"),
            text_field(&tr!("Username"), &form.username)
                .on_input(|text| send(NetworkAddressMessage::UsernameChanged(text)))
                .width(Length::Fill),
        ));
    }
    if form.prompt.needs_domain {
        fields.push(dialog::field(
            tr!("Domain"),
            text_field(&tr!("Domain"), &form.domain)
                .on_input(|text| send(NetworkAddressMessage::DomainChanged(text)))
                .width(Length::Fill),
        ));
    }
    fields.push(dialog::field(
        tr!("Password"),
        text_field(&tr!("Password"), form.password.as_str())
            .secure(true)
            .on_input(|text| {
                send(NetworkAddressMessage::PasswordChanged(Passphrase::new(
                    text,
                )))
            })
            .on_submit(send(NetworkAddressMessage::LoginSubmitted))
            .width(Length::Fill),
    ));
    if form.prompt.saving_supported {
        fields.push(
            check_box(form.remember)
                .label(tr!("Remember password"))
                .on_toggle(|remember| send(NetworkAddressMessage::RememberToggled(remember)))
                .into(),
        );
    }
    let mut body = dialog::fields(fields);
    if form.prompt.rejected {
        body = body.push(dialog::error(tr!(
            "The user name or password was not accepted."
        )));
    }
    let mut actions = vec![cancel_button()];
    if form.prompt.anonymous_supported {
        actions.push(
            normal_button(readable_text(tr!("Connect Anonymously")))
                .on_press(send(NetworkAddressMessage::AnonymousChosen))
                .into(),
        );
    }
    let connect = suggested_button(readable_text(tr!("Connect")));
    actions.push(if form.can_submit() {
        connect
            .on_press(send(NetworkAddressMessage::LoginSubmitted))
            .into()
    } else {
        connect.into()
    });
    Dialog::new(title, body).actions(actions).into()
}

/// 问题原文和选项都来自服务端（按系统语言），原样给用户选；最后一个是主选项（GVfs 的惯例：
/// 「仍然登录」「取消登录」里前一个放右边）。
fn question_panel(title: String, question: &MountQuestion) -> Element<'_, Message> {
    let mut actions: Vec<Element<'_, Message>> = vec![cancel_button()];
    for (index, choice) in question.choices.iter().enumerate().rev() {
        let button = if index == 0 {
            suggested_button(readable_text(choice.clone()))
        } else {
            normal_button(readable_text(choice.clone()))
        };
        actions.push(
            button
                .on_press(send(NetworkAddressMessage::ChoiceSelected(index)))
                .into(),
        );
    }
    Dialog::new(
        title,
        dialog::fields(vec![dialog::hint(question.message.clone())]),
    )
    .actions(actions)
    .into()
}
