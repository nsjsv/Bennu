//! 更新检测：手动查，或者开着「自动检查更新」时一天查一次。只说有新版本、打开它的发布页，不下载、不安装。

use std::time::{Duration, SystemTime};

use futures::stream::{self, Stream};
use semver::Version;

use super::FileBrowser;
use crate::commands::open_web_page_command;
use crate::config::UpdateLastCheck;
use crate::latest_release::{latest_release, release_page, running_version};
use crate::model::{Message, SettingsCategory};
use crate::subscription::Subscription;
use crate::task::Task;

const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// 启动时让开，先把窗口和文件夹摆好。
const FIRST_LOOK: Duration = Duration::from_secs(10);
/// 每小时看一次表，不直接睡满一天：电脑睡着时定时器不走。没查成的也是下一次看表时再试。
const LOOK_EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone)]
pub(crate) enum UpdateMessage {
    AutomaticToggled,
    /// 开着自动检查，又到了看表的时候。
    ClockLookedAt,
    CheckRequested,
    Checked(Result<Version, String>),
    ReleasePageRequested(Version),
}

/// 这次运行里查得怎么样；查成了的记在设置里（[`UpdateLastCheck`]）。
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum UpdateCheck {
    #[default]
    Idle,
    Running,
    Failed(String),
}

impl FileBrowser {
    /// 发出来的比正在用的新：是哪一版。
    pub(crate) fn newer_release(&self) -> Option<&Version> {
        let latest = &self.user_config.updates.last_check.as_ref()?.latest;
        (*latest > running_version()).then_some(latest)
    }

    /// 有新版本，还没在「关于」里看过。
    pub(crate) fn unseen_release(&self) -> Option<&Version> {
        self.newer_release()
            .filter(|newer| self.user_config.updates.seen.as_ref() != Some(newer))
    }

    pub(super) fn update_check_subscription(&self) -> Option<Subscription<Message>> {
        self.user_config
            .updates
            .automatic
            .then(|| Subscription::run(looks_at_the_clock))
    }

    pub(super) fn update_updates(&mut self, message: UpdateMessage) -> Task<Message> {
        match message {
            UpdateMessage::AutomaticToggled => {
                self.user_config.updates.automatic = !self.user_config.updates.automatic;
                Task::batch([
                    self.persist_user_preferences_command(),
                    self.check_for_updates_when_due(),
                ])
            }
            UpdateMessage::ClockLookedAt => self.check_for_updates_when_due(),
            UpdateMessage::CheckRequested => self.check_for_updates(),
            UpdateMessage::Checked(outcome) => self.accept_update_check(outcome),
            UpdateMessage::ReleasePageRequested(version) => {
                open_web_page_command(release_page(&version))
            }
        }
    }

    /// 刚关掉开关时可能还有一次看表在路上，所以这里也问开没开。
    fn check_for_updates_when_due(&mut self) -> Task<Message> {
        let updates = &self.user_config.updates;
        let due = updates.last_check.as_ref().is_none_or(|last| {
            // 记的时间在以后：时钟往回拨过，重新查。
            SystemTime::now()
                .duration_since(last.at)
                .map_or(true, |passed| passed >= CHECK_EVERY)
        });
        match updates.automatic && due {
            true => self.check_for_updates(),
            false => Task::none(),
        }
    }

    fn check_for_updates(&mut self) -> Task<Message> {
        if self.update_check == UpdateCheck::Running {
            return Task::none();
        }
        self.update_check = UpdateCheck::Running;
        Task::perform(latest_release(running_version()), |outcome| {
            Message::Update(UpdateMessage::Checked(outcome))
        })
    }

    fn accept_update_check(&mut self, outcome: Result<Version, String>) -> Task<Message> {
        let latest = match outcome {
            Ok(latest) => latest,
            Err(reason) => {
                // 离线是常事，不弹出来：写在「关于」里。
                tracing::warn!(%reason, "could not check for a newer version");
                self.update_check = UpdateCheck::Failed(reason);
                return Task::none();
            }
        };
        self.update_check = UpdateCheck::Idle;
        self.user_config.updates.last_check = Some(UpdateLastCheck {
            at: SystemTime::now(),
            latest,
        });
        let in_sight = self.settings_window.is_some()
            && self.selected_settings_category == SettingsCategory::About
            && self.settings_subpage.is_none();
        let seen = match in_sight {
            true => self.mark_release_seen(),
            false => Task::none(),
        };
        Task::batch([self.persist_user_preferences_command(), seen])
    }

    /// 「关于」一页摆出来了，上面写着有哪个新版本：不用再提醒。
    pub(super) fn mark_release_seen(&mut self) -> Task<Message> {
        let Some(newer) = self.unseen_release().cloned() else {
            return Task::none();
        };
        self.user_config.updates.seen = Some(newer);
        self.persist_user_preferences_command()
    }
}

fn looks_at_the_clock() -> impl Stream<Item = Message> {
    stream::unfold(FIRST_LOOK, |wait| async move {
        tokio::time::sleep(wait).await;
        Some((Message::Update(UpdateMessage::ClockLookedAt), LOOK_EVERY))
    })
}

#[cfg(test)]
#[path = "updates_tests.rs"]
mod tests;
