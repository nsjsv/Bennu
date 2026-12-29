//! 连一个网络地址：地址栏里打的（smb://、sftp://、ftp://、nfs://、davs://……），局域网里点的
//! 电脑、共享。挂载后打开文件夹，或进去看电脑共享了什么。
//!
//! 挂载时 GVfs 要登录或问问题（SFTP 主机指纹），挂载就先停下，把问题交回来：框里问用户，带着
//! 回答再挂一次。连上的位置不存进侧栏，连着时出现在「网络」里（`load_network_mounts` 的
//! `unsaved`）。

use std::path::PathBuf;

use crate::task::Task;
use bennu_sidebar::{network_mount_error_text, Passphrase};
use desktop_linux::{
    LoginPrompt, MountAnswers, MountLogin, MountQuestion, MountedNetworkConnection,
    NetworkConnection, NetworkMountCredentials, NetworkMountError, NetworkNeighborhood,
    NetworkTarget, PassphraseRetention, QuestionAnswer,
};

use super::network_neighborhood::neighborhood_label;
use super::FileBrowser;
use crate::commands::network_address_mount_command;
use crate::model::{Message, NavigationMode};
use crate::network_connections::NetworkConnectionMountCompletion;

/// 挂载没成功的几种结局：要登录、问了问题、登录被拒了、别的失败。
#[derive(Debug, Clone)]
pub(crate) enum NetworkAddressFailure {
    Login(LoginPrompt),
    Question(MountQuestion),
    Refused(String),
    Failed(String),
}

impl From<NetworkMountError> for NetworkAddressFailure {
    fn from(error: NetworkMountError) -> Self {
        let text = network_mount_error_text(&error);
        match error {
            NetworkMountError::LoginRequired { prompt, .. } => Self::Login(prompt),
            NetworkMountError::QuestionAsked { question, .. } => Self::Question(question),
            NetworkMountError::AuthenticationFailed { .. } => Self::Refused(text),
            _ => Self::Failed(text),
        }
    }
}

/// 连上之后去哪儿。
#[derive(Debug, Clone)]
pub(crate) enum NetworkArrival {
    Folder(PathBuf),
    Neighborhood(NetworkNeighborhood),
}

#[derive(Debug, Clone)]
pub(crate) enum NetworkAddressMessage {
    Mounted(u64, Result<NetworkArrival, NetworkAddressFailure>),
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
    pub(crate) target: NetworkTarget,
    pub(crate) step: NetworkAddressStep,
    pub(super) answers: MountAnswers,
    /// 替侧栏里存下的这个连接问的：问完连成什么样都交回给它。
    saved: Option<NetworkConnection>,
    /// 第几次挂载：关掉框、又打了别的地址之后，迟到的结果对不上号就不管。
    attempt: u64,
}

impl NetworkAddressOpen {
    pub(crate) fn label(&self) -> String {
        match &self.target {
            NetworkTarget::Location(location) => location.label(),
            NetworkTarget::Neighborhood(place) => neighborhood_label(place),
        }
    }

    pub(crate) fn uri(&self) -> &str {
        match &self.target {
            NetworkTarget::Location(location) => &location.uri,
            NetworkTarget::Neighborhood(place) => place.uri(),
        }
    }
}

impl FileBrowser {
    /// 地址栏提交了网络地址，局域网里点了电脑、共享。
    pub(super) fn open_network_address(&mut self, target: NetworkTarget) -> Task<Message> {
        let attempt = self.network_address_attempts + 1;
        self.network_address_attempts = attempt;
        self.network_address = Some(NetworkAddressOpen {
            target: target.clone(),
            step: NetworkAddressStep::Connecting,
            answers: MountAnswers::default(),
            saved: None,
            attempt,
        });
        network_address_mount_command(attempt, target, MountAnswers::default())
    }

    /// 连存下的连接时服务器问了问题：问用户，答了带着原来的登录接着连。
    pub(super) fn ask_for_network_connection(
        &mut self,
        connection: NetworkConnection,
        credentials: Option<NetworkMountCredentials>,
        question: MountQuestion,
    ) {
        self.network_address = Some(NetworkAddressOpen {
            target: NetworkTarget::Location(connection.location()),
            step: NetworkAddressStep::Question(question),
            answers: MountAnswers {
                login: credentials.map(MountLogin::from),
                question: None,
            },
            saved: Some(connection),
            attempt: self.network_address_attempts,
        });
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
        network_address_mount_command(attempt, open.target.clone(), open.answers.clone())
    }

    fn accept_network_address_mounted(
        &mut self,
        attempt: u64,
        result: Result<NetworkArrival, NetworkAddressFailure>,
    ) -> Task<Message> {
        let Some(open) = self
            .network_address
            .as_mut()
            .filter(|open| open.attempt == attempt)
        else {
            return Task::none();
        };
        if let Some(connection) = open.saved.take() {
            self.network_address = None;
            let result = result.map(|arrival| match arrival {
                NetworkArrival::Folder(mount_path) => MountedNetworkConnection {
                    connection: connection.clone(),
                    mount_path,
                },
                NetworkArrival::Neighborhood(_) => unreachable!("存下的连接都是文件夹"),
            });
            return self.accept_network_connection_mounted(
                connection,
                NetworkConnectionMountCompletion::NavigateToMount,
                result,
            );
        }
        match result {
            Ok(NetworkArrival::Folder(path)) => {
                self.network_address = None;
                Task::batch([
                    self.navigate_to(path, NavigationMode::RecordHistory),
                    self.refresh_network_mount_states(),
                ])
            }
            Ok(NetworkArrival::Neighborhood(place)) => {
                self.network_address = None;
                self.show_network_neighborhood(place, NavigationMode::RecordHistory)
            }
            Err(NetworkAddressFailure::Login(prompt)) => {
                let in_address = match &open.target {
                    NetworkTarget::Location(location) => location.username(),
                    NetworkTarget::Neighborhood(_) => None,
                };
                let username = in_address.or_else(|| match &open.answers.login {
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
            Err(NetworkAddressFailure::Refused(error) | NetworkAddressFailure::Failed(error)) => {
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
