//! 更新检测记下的几样。各是设置文档顶层的一个键：几个 Bennu 进程各改各的键，一个查完记时间，不会把另一个刚关掉的开关又打开。

use std::time::SystemTime;

use semver::Version;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct UpdatePreferences {
    /// 自己每天查一次。默认关：没开就一次网都不联。
    #[serde(default, rename = "update_check_enabled")]
    pub(crate) automatic: bool,
    /// 上次查成的；`None` = 还没查过。
    #[serde(default, rename = "update_last_check")]
    pub(crate) last_check: Option<UpdateLastCheck>,
    /// 在「关于」里看过的那个新版本，不再用圆点提醒。
    #[serde(default, rename = "update_seen_version")]
    pub(crate) seen: Option<Version>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct UpdateLastCheck {
    pub(crate) at: SystemTime,
    pub(crate) latest: Version,
}

#[cfg(test)]
mod tests {
    use bennu_state::{merge_stored_preferences, PreferencesChange};

    use super::*;
    use crate::config::{default_user_config, StoredUserPreferences, UserPreferences};

    fn stored(updates: UpdatePreferences) -> StoredUserPreferences {
        let mut config = default_user_config();
        config.updates = updates;
        UserPreferences::from_user_config(&config).to_stored()
    }

    #[test]
    fn a_check_finishing_here_does_not_undo_the_switch_turned_off_elsewhere() {
        let on = UpdatePreferences {
            automatic: true,
            ..UpdatePreferences::default()
        };
        let checked = UpdatePreferences {
            last_check: Some(UpdateLastCheck {
                at: SystemTime::now(),
                latest: Version::parse("0.7.0-rc.4").unwrap(),
            }),
            ..on.clone()
        };
        let change = PreferencesChange {
            seen: stored(on),
            current: stored(checked.clone()),
        };
        let turned_off = stored(UpdatePreferences::default());
        let merged = merge_stored_preferences(&change, &turned_off).unwrap();
        let read = UserPreferences::from_stored(merged, &default_user_config());
        let expected = UpdatePreferences {
            automatic: false,
            ..checked
        };
        assert_eq!(read.preferences.updates, expected);
    }
}
