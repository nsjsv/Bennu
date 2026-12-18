//! 要密码的框：解锁加密盘、压缩包的密码、连网络位置（登录，或者服务器问的问题）。字、按了发的消息和 iced 版一样。

use bennu_sidebar::{EncryptedUnlock, Passphrase};
use tondo_ui::{
    button, checkbox, column, password_input, segmented, space, switch, text, text_input, Element,
    TextSize, Tone,
};

use super::dialogs::actions;
use super::MainShell;
use crate::app::archive_extraction::{
    ArchiveExtractionMessage, ArchiveExtractionState, ArchiveJob,
};
use crate::app::archive_member_password::{
    ArchiveMemberPasswordAction, ArchiveMemberPasswordMessage, ArchiveMemberPasswordState,
};
use crate::app::archive_password::ArchivePasswordDraft;
use crate::app::asks::{into_subtitle, path_name};
use crate::app::encrypted_unlock::EncryptedUnlockMessage;
use crate::app::network_address::{
    LoginForm, NetworkAddressMessage, NetworkAddressOpen, NetworkAddressStep,
};
use crate::formatting::format_middle_ellipsized_text;
use crate::model::Message;
use crate::network_connections::{
    NetworkConnectionEditorMode, NetworkConnectionEditorState, NetworkConnectionMessage,
};
use crate::view::{network_connection_editor_action, network_connection_editor_title};
use desktop_linux::NetworkProtocol;

/// 出错的那句最多这么多字。
const ERROR_MAX_CHARS: usize = 96;

pub(super) fn encrypted_unlock(unlock: &EncryptedUnlock) -> Element<MainShell> {
    let send = |message| Message::EncryptedUnlock(message);
    let unlocking = unlock.is_unlocking();
    let mut passphrase = password_input(unlock.passphrase().as_str()).focused(true);
    let mut remember = checkbox(tr!("Remember password"), unlock.remembers());
    if !unlocking {
        passphrase = passphrase
            .on_change(move |shell: &mut MainShell, text| {
                shell.dispatch(send(EncryptedUnlockMessage::PassphraseChanged(
                    Passphrase::new(text),
                )));
            })
            .on_submit(move |shell: &mut MainShell| {
                shell.dispatch(send(EncryptedUnlockMessage::Submitted));
            });
        remember = remember.on_toggle(move |shell: &mut MainShell, remember| {
            shell.dispatch(send(EncryptedUnlockMessage::RememberToggled(remember)));
        });
    }
    let mut body = vec![
        hint(tr!(
            "This drive is encrypted. Enter its password to unlock it."
        )),
        field(tr!("Password"), passphrase.into()),
        remember.into(),
    ];
    body.extend(unlock.problem().map(|problem| error(problem.to_owned())));
    let submit = match (unlocking, unlock.can_submit()) {
        (true, _) => button(tr!("Unlocking...")).primary(),
        (false, true) => button(tr!("Unlock"))
            .primary()
            .on_press(move |shell: &mut MainShell| {
                shell.dispatch(send(EncryptedUnlockMessage::Submitted));
            }),
        (false, false) => button(tr!("Unlock")).primary(),
    };
    framed(unlock.title(), None, body, vec![cancel(), submit.into()])
}

/// 解压、检查之前问压缩包的密码（打得开的不问）。
pub(super) fn archive_extraction(state: &ArchiveExtractionState) -> Element<MainShell> {
    let send = |message| Message::ArchiveExtraction(message);
    let checking = state.is_checking_password();
    let mut body = vec![
        hint(match checking {
            true => tr!("Checking password..."),
            false => tr!("Enter the archive password to continue."),
        }),
        archive_password(
            state.password(),
            !checking,
            move |password| send(ArchiveExtractionMessage::PasswordChanged(password)),
            send(ArchiveExtractionMessage::Submitted),
        ),
    ];
    body.extend(
        state
            .validation_error()
            .map(|problem| error(problem.to_owned())),
    );
    let (title, subtitle) = match state.job() {
        ArchiveJob::Extract(request) => (
            tr!("Extract Archive"),
            into_subtitle(&path_name(&request.archive), &request.landing_directory),
        ),
        ArchiveJob::Check(request) => (tr!("Check Archive"), path_name(&request.archive)),
    };
    let label = match (checking, state.job()) {
        (true, _) => tr!("Checking..."),
        (false, ArchiveJob::Extract(_)) => tr!("Extract"),
        (false, ArchiveJob::Check(_)) => tr!("Check"),
    };
    let mut submit = button(label).primary();
    if !checking {
        submit = submit.on_press(move |shell: &mut MainShell| {
            shell.dispatch(send(ArchiveExtractionMessage::Submitted));
        });
    }
    framed(title, Some(subtitle), body, vec![cancel(), submit.into()])
}

/// 拖出、打开压缩包里的一项时要的密码。
pub(super) fn archive_member_password(state: &ArchiveMemberPasswordState) -> Element<MainShell> {
    let send = |message| Message::ArchiveMemberPassword(message);
    let can_submit = state.can_submit_password();
    let mut body = vec![
        hint(tr!("Enter the archive password to continue.")),
        archive_password(
            state.password(),
            can_submit,
            move |password| send(ArchiveMemberPasswordMessage::PasswordChanged(password)),
            send(ArchiveMemberPasswordMessage::Submitted),
        ),
    ];
    body.extend(
        state
            .validation_error()
            .map(|problem| error(problem.to_owned())),
    );
    // 打开的那种重试着的时候写「正在打开」；拖出的一按就排队了。
    let (title, label, busy) = match state.action() {
        ArchiveMemberPasswordAction::Extract { .. } => {
            (tr!("Extract Archive"), tr!("Extract"), tr!("Extract"))
        }
        ArchiveMemberPasswordAction::Open { .. } => (tr!("Open"), tr!("Open"), tr!("Opening...")),
    };
    let submit = match can_submit {
        true => button(label)
            .primary()
            .on_press(move |shell: &mut MainShell| {
                shell.dispatch(send(ArchiveMemberPasswordMessage::Submitted));
            }),
        false => button(busy).primary(),
    };
    framed(title, None, body, vec![cancel(), submit.into()])
}

fn archive_password(
    draft: &ArchivePasswordDraft,
    editable: bool,
    changed: impl Fn(ArchivePasswordDraft) -> Message + 'static,
    submitted: Message,
) -> Element<MainShell> {
    let mut input = password_input(draft.as_str()).focused(true);
    if editable {
        input = input
            .on_change(move |shell: &mut MainShell, password| {
                shell.dispatch(changed(ArchivePasswordDraft::new(password)));
            })
            .on_submit(move |shell: &mut MainShell| shell.dispatch(submitted.clone()));
    }
    field(tr!("Password"), input.into())
}

/// 连网络位置：连着、要登录、服务器问了个问题。
pub(super) fn network_address(open: &NetworkAddressOpen) -> Element<MainShell> {
    let title = tr!("Connect to %1", open.label());
    match &open.step {
        NetworkAddressStep::Connecting => framed(
            title,
            None,
            vec![hint(tr!("Connecting to %1...", open.uri()))],
            vec![cancel()],
        ),
        NetworkAddressStep::Login(form) => login(title, form),
        // 问题和选项是服务器按系统语言写的，原样给。第一个是主选项，放最右边。
        NetworkAddressStep::Question(question) => {
            let mut buttons = vec![cancel()];
            for (index, choice) in question.choices.iter().enumerate().rev() {
                let mut answer = button(choice.clone());
                if index == 0 {
                    answer = answer.primary();
                }
                buttons.push(
                    answer
                        .on_press(move |shell: &mut MainShell| {
                            shell.dispatch(network(NetworkAddressMessage::ChoiceSelected(index)));
                        })
                        .into(),
                );
            }
            framed(title, None, vec![hint(question.message.clone())], buttons)
        }
    }
}

fn login(title: String, form: &LoginForm) -> Element<MainShell> {
    let mut body = vec![hint(form.prompt.message.clone())];
    if form.prompt.needs_username {
        body.push(field(
            tr!("Username"),
            text_input(form.username.as_str())
                .on_change(|shell: &mut MainShell, text| {
                    shell.dispatch(network(NetworkAddressMessage::UsernameChanged(text)));
                })
                .into(),
        ));
    }
    if form.prompt.needs_domain {
        body.push(field(
            tr!("Domain"),
            text_input(form.domain.as_str())
                .on_change(|shell: &mut MainShell, text| {
                    shell.dispatch(network(NetworkAddressMessage::DomainChanged(text)));
                })
                .into(),
        ));
    }
    body.push(field(
        tr!("Password"),
        password_input(form.password.as_str())
            .on_change(|shell: &mut MainShell, text| {
                shell.dispatch(network(NetworkAddressMessage::PasswordChanged(
                    Passphrase::new(text),
                )));
            })
            .on_submit(|shell: &mut MainShell| {
                shell.dispatch(network(NetworkAddressMessage::LoginSubmitted));
            })
            .into(),
    ));
    if form.prompt.saving_supported {
        body.push(
            checkbox(tr!("Remember password"), form.remember)
                .on_toggle(|shell: &mut MainShell, remember| {
                    shell.dispatch(network(NetworkAddressMessage::RememberToggled(remember)));
                })
                .into(),
        );
    }
    if form.prompt.rejected {
        body.push(error(tr!("The user name or password was not accepted.")));
    }
    let mut buttons = vec![cancel()];
    if form.prompt.anonymous_supported {
        buttons.push(
            button(tr!("Connect Anonymously"))
                .on_press(|shell: &mut MainShell| {
                    shell.dispatch(network(NetworkAddressMessage::AnonymousChosen));
                })
                .into(),
        );
    }
    let mut connect = button(tr!("Connect")).primary();
    if form.can_submit() {
        connect = connect.on_press(|shell: &mut MainShell| {
            shell.dispatch(network(NetworkAddressMessage::LoginSubmitted));
        });
    }
    buttons.push(connect.into());
    framed(title, None, body, buttons)
}

/// 加、改一个网络位置（侧栏里的），或者连一个（只填登录）。
pub(super) fn network_connection_editor(
    editor: &NetworkConnectionEditorState,
) -> Element<MainShell> {
    let send = |message| Message::NetworkConnection(message);
    let save = |shell: &mut MainShell| {
        shell.dispatch(Message::NetworkConnection(
            NetworkConnectionMessage::EditorSaved,
        ));
    };
    let editable = editor.mode != NetworkConnectionEditorMode::Connect;
    let mut label = text_input(editor.label.as_str());
    let mut uri = text_input(editor.uri.as_str())
        .placeholder("smb://server/share")
        .on_submit(save);
    if editable {
        label = label.on_change(move |shell: &mut MainShell, value| {
            shell.dispatch(send(NetworkConnectionMessage::EditorLabelChanged(value)));
        });
        uri = uri.on_change(move |shell: &mut MainShell, value| {
            shell.dispatch(send(NetworkConnectionMessage::EditorUriChanged(value)));
        });
    }
    let mut body = Vec::new();
    if editable {
        let protocols = NetworkProtocol::ALL;
        let selected = protocols
            .iter()
            .position(|protocol| *protocol == editor.protocol)
            .expect("编辑框里的协议是 ALL 里的一个");
        body.push(field(
            tr!("Protocol"),
            segmented(protocols.iter().map(|protocol| protocol.label()), selected)
                .on_select(move |shell: &mut MainShell, index| {
                    let protocol = NetworkProtocol::ALL[index];
                    shell.dispatch(send(NetworkConnectionMessage::EditorProtocolSelected(
                        protocol,
                    )));
                })
                .into(),
        ));
    }
    body.push(field(tr!("Name"), label.into()));
    body.push(field(tr!("Address"), uri.into()));
    body.push(field(
        tr!("Username"),
        text_input(editor.username.as_str())
            .on_change(move |shell: &mut MainShell, value| {
                shell.dispatch(send(NetworkConnectionMessage::EditorUsernameChanged(value)));
            })
            .on_submit(save)
            .into(),
    ));
    body.push(field(
        tr!("Password"),
        password_input(editor.password.as_str())
            .on_change(move |shell: &mut MainShell, value| {
                shell.dispatch(send(NetworkConnectionMessage::EditorPasswordChanged(value)));
            })
            .on_submit(save)
            .into(),
    ));
    if editable {
        body.push(
            switch(tr!("Connect on startup"), editor.auto_connect)
                .on_toggle(move |shell: &mut MainShell, on| {
                    shell.dispatch(send(NetworkConnectionMessage::EditorAutoConnectToggled(on)));
                })
                .into(),
        );
    }
    body.extend(
        editor
            .error
            .as_ref()
            .map(|problem| error(format_middle_ellipsized_text(problem, ERROR_MAX_CHARS))),
    );
    let cancel = button(tr!("Cancel"))
        .plain()
        .on_press(move |shell: &mut MainShell| {
            shell.dispatch(send(NetworkConnectionMessage::EditorCanceled));
        });
    let confirm = button(network_connection_editor_action(editor))
        .primary()
        .on_press(save);
    framed(
        network_connection_editor_title(editor.mode),
        None,
        body,
        vec![cancel.into(), confirm.into()],
    )
}

fn network(message: NetworkAddressMessage) -> Message {
    Message::NetworkAddress(message)
}

/// 标题（和下面一行小字）、内容、靠右的一排按钮。
fn framed(
    title: String,
    subtitle: Option<String>,
    body: Vec<Element<MainShell>>,
    buttons: Vec<Element<MainShell>>,
) -> Element<MainShell> {
    let mut heading = vec![Element::from(text(title).size(TextSize::Title))];
    heading.extend(subtitle.map(|subtitle| {
        text(subtitle)
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .into()
    }));
    column![
        tondo_ui::column(heading).gap(4.0),
        tondo_ui::column(body).gap(10.0),
        space(0, 4),
        actions(buttons),
    ]
    .gap(12.0)
    .into()
}

/// 上面一行小字标签，下面是输入框。
fn field(label: String, input: Element<MainShell>) -> Element<MainShell> {
    column![text(label).size(TextSize::Caption).tone(Tone::Muted), input]
        .gap(6.0)
        .into()
}

fn hint(line: String) -> Element<MainShell> {
    text(line).tone(Tone::Muted).into()
}

fn error(line: String) -> Element<MainShell> {
    text(line).size(TextSize::Caption).tone(Tone::Danger).into()
}

fn cancel() -> Element<MainShell> {
    button(tr!("Cancel"))
        .plain()
        .on_press(|shell: &mut MainShell| shell.dispatch(Message::DismissFloating))
        .into()
}
