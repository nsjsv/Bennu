//! 挂载时 GVfs 的提问（要登录、问问题）怎么回答。
//!
//! 只用用户事先给的回答；没有的就放弃，把问题原样交回界面去问——不替用户做决定（比如 SFTP 的
//! 主机指纹）。登录只回答一次：密码不对时 GVfs 会再问，第二次放弃并说明刚给的被拒了。

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

use gio::prelude::{MountOperationExt, ObjectExt};

use crate::encrypted_volumes::PassphraseRetention;

/// 用户事先给的回答。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MountAnswers {
    pub login: Option<MountLogin>,
    pub question: Option<QuestionAnswer>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum MountLogin {
    Anonymous,
    User {
        username: Option<String>,
        domain: Option<String>,
        password: String,
        /// 记住时交给 GVfs 存进系统钥匙串，下次它自己找到，不再问。
        retention: PassphraseRetention,
    },
}

impl fmt::Debug for MountAnswers {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let login = match &self.login {
            None => "none",
            Some(MountLogin::Anonymous) => "anonymous",
            Some(MountLogin::User { .. }) => "user (password redacted)",
        };
        formatter
            .debug_struct("MountAnswers")
            .field("login", &login)
            .field("question", &self.question)
            .finish()
    }
}

/// 对某个问题选第几个选项。问题原文对得上才用，换了问题就再问用户。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionAnswer {
    pub question: String,
    pub choice: usize,
}

/// GVfs 要登录：要哪几项、它给的默认用户名和域、能不能匿名、能不能记住；`rejected` 表示
/// 刚给的用户名密码被拒了。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginPrompt {
    pub message: String,
    pub default_user: String,
    pub default_domain: String,
    pub needs_username: bool,
    pub needs_domain: bool,
    pub anonymous_supported: bool,
    pub saving_supported: bool,
    pub rejected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountQuestion {
    pub message: String,
    pub choices: Vec<String>,
}

/// 挂载过程中没能回答的提问；挂载以 `FailedHandled` 结束时据此说明原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum UnansweredPrompt {
    Login(LoginPrompt),
    Question(MountQuestion),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LoginReply {
    Provide {
        username: Option<String>,
        domain: Option<String>,
        password: Option<String>,
        anonymous: bool,
        save: gio::PasswordSave,
    },
    Decline(LoginPrompt),
}

/// 只填 GVfs 要的项：用户没填用户名、域时用它给的默认值（SMB 的 WORKGROUP 等）。
pub(super) fn login_reply(
    login: Option<&MountLogin>,
    already_answered: bool,
    message: &str,
    default_user: &str,
    default_domain: &str,
    flags: gio::AskPasswordFlags,
) -> LoginReply {
    let prompt = LoginPrompt {
        message: message.to_owned(),
        default_user: default_user.to_owned(),
        default_domain: default_domain.to_owned(),
        needs_username: flags.contains(gio::AskPasswordFlags::NEED_USERNAME),
        needs_domain: flags.contains(gio::AskPasswordFlags::NEED_DOMAIN),
        anonymous_supported: flags.contains(gio::AskPasswordFlags::ANONYMOUS_SUPPORTED),
        saving_supported: flags.contains(gio::AskPasswordFlags::SAVING_SUPPORTED),
        rejected: already_answered,
    };
    if already_answered {
        return LoginReply::Decline(prompt);
    }
    match login {
        Some(MountLogin::Anonymous) if prompt.anonymous_supported => LoginReply::Provide {
            username: None,
            domain: None,
            password: None,
            anonymous: true,
            save: gio::PasswordSave::Never,
        },
        Some(MountLogin::User {
            username,
            domain,
            password,
            retention,
        }) if !password.is_empty() => LoginReply::Provide {
            username: prompt
                .needs_username
                .then(|| username.clone().unwrap_or_else(|| default_user.to_owned())),
            domain: prompt
                .needs_domain
                .then(|| domain.clone().unwrap_or_else(|| default_domain.to_owned())),
            password: flags
                .contains(gio::AskPasswordFlags::NEED_PASSWORD)
                .then(|| password.clone()),
            anonymous: false,
            save: match retention {
                PassphraseRetention::Remember if prompt.saving_supported => {
                    gio::PasswordSave::Permanently
                }
                _ => gio::PasswordSave::Never,
            },
        },
        _ => LoginReply::Decline(prompt),
    }
}

pub(super) fn mount_operation(
    answers: MountAnswers,
    unanswered: Rc<RefCell<Option<UnansweredPrompt>>>,
) -> gio::MountOperation {
    let operation = gio::MountOperation::new();
    let answered = Cell::new(false);
    let login_unanswered = unanswered.clone();
    let login = answers.login;
    operation.connect_ask_password(move |operation, message, user, domain, flags| {
        let reply = login_reply(
            login.as_ref(),
            answered.replace(true),
            message,
            user,
            domain,
            flags,
        );
        match reply {
            LoginReply::Provide {
                username,
                domain,
                password,
                anonymous,
                save,
            } => {
                operation.set_anonymous(anonymous);
                operation.set_username(username.as_deref());
                operation.set_domain(domain.as_deref());
                operation.set_password(password.as_deref());
                operation.set_password_save(save);
                operation.reply(gio::MountOperationResult::Handled);
            }
            LoginReply::Decline(prompt) => {
                login_unanswered.replace(Some(UnansweredPrompt::Login(prompt)));
                operation.reply(gio::MountOperationResult::Aborted);
            }
        }
    });
    let question_answer = answers.question;
    operation.connect_local("ask-question", false, move |values| {
        let operation = values.first()?.get::<gio::MountOperation>().ok()?;
        let message = values
            .get(1)
            .and_then(|value| value.get::<String>().ok())
            .unwrap_or_default();
        let choices: Vec<String> = values
            .get(2)
            .and_then(|value| value.get::<gio::glib::StrV>().ok())
            .map(|choices| choices.iter().map(|choice| choice.to_string()).collect())
            .unwrap_or_default();
        match &question_answer {
            Some(answer) if answer.question == message && answer.choice < choices.len() => {
                operation.set_choice(answer.choice as i32);
                operation.reply(gio::MountOperationResult::Handled);
            }
            _ => {
                unanswered.replace(Some(UnansweredPrompt::Question(MountQuestion {
                    message,
                    choices,
                })));
                operation.reply(gio::MountOperationResult::Aborted);
            }
        }
        None
    });
    operation
}
