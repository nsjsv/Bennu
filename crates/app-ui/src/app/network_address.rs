//! 地址栏里打的网络地址（smb://、sftp://、ftp://、nfs://、davs://……）：挂载后打开。
//!
//! 挂载时 GVfs 要登录或问问题（SFTP 主机指纹），挂载就先停下，把问题交回来：框里问用户，带着
//! 回答再挂一次。连上的位置不存进侧栏，连着时出现在「网络」里（`load_network_mounts` 的
//! `unsaved`）。

use std::path::PathBuf;

use bennu_sidebar::Passphrase;
use desktop_linux::{
    LoginPrompt, MountAnswers, MountLogin, MountQuestion, NetworkLocation, PassphraseRetention,
    QuestionAnswer,
};
use iced::Task;

use super::FileBrowser;
use crate::commands::network_address_mount_command;
use crate::model::{Message, NavigationMode};

/// 挂载没成功的三种结局：要登录、问了问题、别的失败。
#[derive(Debug, Clone)]
pub(crate) enum NetworkAddressFailure {
    Login(LoginPrompt),
    Question(MountQuestion),
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) enum NetworkAddressMessage {
    Mounted(u64, Result<PathBuf, NetworkAddressFailure>),
    UsernameChanged(String),
    DomainChanged(String),
    PasswordChanged(Passphrase),
    RememberToggled(bool),
    LoginSubmitted,
    AnonymousChosen,
    ChoiceSelected(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoginForm {
    pub(crate) prompt: LoginPrompt,
    pub(crate) username: String,
    pub(crate) domain: String,
    pub(crate) password: Passphrase,
    pub(crate) remember: bool,
}

impl LoginForm {
    fn new(prompt: LoginPrompt, username_in_address: Option<String>) -> Self {
        Self {
            username: username_in_address.unwrap_or_else(|| prompt.default_user.clone()),
            domain: prompt.default_domain.clone(),
            password: Passphrase::default(),
            remember: false,
            prompt,
        }
    }

    pub(crate) fn can_submit(&self) -> bool {
        !self.password.as_str().is_empty()
            && (!self.prompt.needs_username || !self.username.trim().is_empty())
    }

    fn login(&self) -> MountLogin {
        let filled = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        MountLogin::User {
            username: filled(&self.username),
            domain: filled(&self.domain),
            password: self.password.as_str().to_owned(),
            retention: if self.remember {
                PassphraseRetention::Remember
            } else {
                PassphraseRetention::Forget
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NetworkAddressStep {
    Connecting,
    Login(LoginForm),
    Question(MountQuestion),
}

#[derive(Debug, Clone)]
pub(crate) struct NetworkAddressOpen {
    pub(crate) location: NetworkLocation,
    pub(crate) step: NetworkAddressStep,
    answers: MountAnswers,
    /// 第几次挂载：关掉框、又打了别的地址之后，迟到的结果对不上号就不管。
    attempt: u64,
}

impl FileBrowser {
    /// 地址栏提交了网络地址。
    pub(super) fn open_network_address(&mut self, location: NetworkLocation) -> Task<Message> {
        let attempt = self.network_address_attempts + 1;
        self.network_address_attempts = attempt;
        self.network_address = Some(NetworkAddressOpen {
            location: location.clone(),
            step: NetworkAddressStep::Connecting,
            answers: MountAnswers::default(),
            attempt,
        });
        network_address_mount_command(attempt, location, MountAnswers::default())
    }

    pub(super) fn handle_network_address_message(
        &mut self,
        message: NetworkAddressMessage,
    ) -> Task<Message> {
        if let NetworkAddressMessage::Mounted(attempt, result) = message {
            return self.accept_network_address_mounted(attempt, result);
        }
        let Some(open) = &mut self.network_address else {
            return Task::none();
        };
        match (&mut open.step, message) {
            (NetworkAddressStep::Login(form), NetworkAddressMessage::UsernameChanged(text)) => {
                form.username = text;
            }
            (NetworkAddressStep::Login(form), NetworkAddressMessage::DomainChanged(text)) => {
                form.domain = text;
            }
            (NetworkAddressStep::Login(form), NetworkAddressMessage::PasswordChanged(text)) => {
                form.password = text;
            }
            (NetworkAddressStep::Login(form), NetworkAddressMessage::RememberToggled(remember)) => {
                form.remember = remember;
            }
            (NetworkAddressStep::Login(form), NetworkAddressMessage::LoginSubmitted) => {
                if !form.can_submit() {
                    return Task::none();
                }
                let login = form.login();
                return self.retry_network_address(|answers| answers.login = Some(login));
            }
            (NetworkAddressStep::Login(form), NetworkAddressMessage::AnonymousChosen)
                if form.prompt.anonymous_supported =>
            {
                return self
                    .retry_network_address(|answers| answers.login = Some(MountLogin::Anonymous));
            }
            (
                NetworkAddressStep::Question(question),
                NetworkAddressMessage::ChoiceSelected(choice),
            ) if choice < question.choices.len() => {
                let answer = QuestionAnswer {
                    question: question.message.clone(),
                    choice,
                };
                return self.retry_network_address(|answers| answers.question = Some(answer));
            }
            _ => {}
        }
        Task::none()
    }

    /// 带上新给的回答再挂一次（之前给过的回答留着：先问了主机指纹、又要密码时两个都要）。
    fn retry_network_address(&mut self, answer: impl FnOnce(&mut MountAnswers)) -> Task<Message> {
        let attempt = self.network_address_attempts + 1;
        let Some(open) = &mut self.network_address else {
            return Task::none();
        };
        self.network_address_attempts = attempt;
        answer(&mut open.answers);
        open.step = NetworkAddressStep::Connecting;
        open.attempt = attempt;
        network_address_mount_command(attempt, open.location.clone(), open.answers.clone())
    }

    fn accept_network_address_mounted(
        &mut self,
        attempt: u64,
        result: Result<PathBuf, NetworkAddressFailure>,
    ) -> Task<Message> {
        let Some(open) = self
            .network_address
            .as_mut()
            .filter(|open| open.attempt == attempt)
        else {
            return Task::none();
        };
        match result {
            Ok(path) => {
                self.network_address = None;
                Task::batch([
                    self.navigate_to(path, NavigationMode::RecordHistory),
                    self.refresh_network_mount_states(),
                ])
            }
            Err(NetworkAddressFailure::Login(prompt)) => {
                let username = open
                    .location
                    .username()
                    .or_else(|| match &open.answers.login {
                        Some(MountLogin::User { username, .. }) => username.clone(),
                        _ => None,
                    });
                open.step = NetworkAddressStep::Login(LoginForm::new(prompt, username));
                Task::none()
            }
            Err(NetworkAddressFailure::Question(question)) => {
                open.step = NetworkAddressStep::Question(question);
                Task::none()
            }
            Err(NetworkAddressFailure::Failed(error)) => {
                self.network_address = None;
                self.show_global_error(tr!("Could not connect network location: %1", error));
                Task::none()
            }
        }
    }
}

#[cfg(test)]
#[path = "network_address_tests.rs"]
mod tests;
