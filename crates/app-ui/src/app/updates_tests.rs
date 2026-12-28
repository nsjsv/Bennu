use super::*;
use crate::config::{self, UpdatePreferences};
use crate::tondo_windows::SettingsWindow;

const HOUR: Duration = Duration::from_secs(60 * 60);

fn browser_with(updates: UpdatePreferences) -> FileBrowser {
    let mut config = config::default_user_config();
    config.updates = updates;
    FileBrowser::new(config).0
}

/// 上次查成是 `passed` 以前。
fn checked(passed: Duration) -> UpdatePreferences {
    UpdatePreferences {
        automatic: true,
        last_check: Some(UpdateLastCheck {
            at: SystemTime::now() - passed,
            latest: running_version(),
        }),
        seen: None,
    }
}

fn say(browser: &mut FileBrowser, message: UpdateMessage) {
    drop(browser.update_updates(message));
}

#[test]
fn nothing_is_asked_of_the_network_until_the_switch_is_on() {
    let mut browser = browser_with(UpdatePreferences::default());
    assert!(browser.update_check_subscription().is_none());
    say(&mut browser, UpdateMessage::ClockLookedAt);
    assert_eq!(browser.update_check, UpdateCheck::Idle);

    say(&mut browser, UpdateMessage::AutomaticToggled);
    assert!(browser.update_check_subscription().is_some());
    assert_eq!(browser.update_check, UpdateCheck::Running, "打开了马上查");
}

#[test]
fn an_automatic_check_waits_a_day_after_the_last_one_that_worked() {
    let runs = |updates| {
        let mut browser = browser_with(updates);
        say(&mut browser, UpdateMessage::ClockLookedAt);
        browser.update_check == UpdateCheck::Running
    };
    assert!(!runs(checked(HOUR)));
    assert!(runs(checked(25 * HOUR)));

    let mut set_back = checked(Duration::ZERO);
    let last = set_back.last_check.as_mut().expect("刚写的");
    last.at = SystemTime::now() + 48 * HOUR;
    assert!(runs(set_back), "时钟往回拨过");
}

#[test]
fn a_check_that_failed_is_tried_again_at_the_next_look() {
    let mut browser = browser_with(checked(25 * HOUR));
    let before = browser.user_config.updates.clone();
    let failed = || UpdateMessage::Checked(Err("offline".to_owned()));
    say(&mut browser, failed());
    assert_eq!(
        browser.update_check,
        UpdateCheck::Failed("offline".to_owned())
    );
    assert_eq!(browser.user_config.updates, before);
    assert_eq!(browser.current_error(), None, "只写在「关于」里");

    say(&mut browser, UpdateMessage::ClockLookedAt);
    assert_eq!(browser.update_check, UpdateCheck::Running);
}

#[test]
fn a_new_release_is_pointed_out_until_it_was_seen_in_about() {
    let mut browser = browser_with(UpdatePreferences::default());
    let found = |browser: &mut FileBrowser, version: Version| {
        say(browser, UpdateMessage::Checked(Ok(version)));
    };
    found(&mut browser, Version::new(0, 1, 0));
    assert_eq!(browser.newer_release(), None, "比正在用的旧");

    let new = Version::new(99, 0, 0);
    found(&mut browser, new.clone());
    assert_eq!(browser.unseen_release(), Some(&new));

    drop(browser.select_settings_category(SettingsCategory::About));
    assert_eq!(browser.unseen_release(), None);
    assert_eq!(browser.newer_release(), Some(&new), "「关于」里还写着");
    found(&mut browser, new);
    assert_eq!(browser.unseen_release(), None);

    // 开着「关于」查到的，当场就看见了。
    browser.settings_window = Some(SettingsWindow::open(1.0, None, &[]));
    found(&mut browser, Version::new(99, 0, 1));
    assert_eq!(browser.unseen_release(), None);

    // 在日志页里查到的，回到「关于」才算看过。
    browser.settings_subpage = Some(crate::model::SettingsSubpage::Logs);
    found(&mut browser, Version::new(99, 0, 2));
    assert!(browser.unseen_release().is_some());
    drop(browser.close_settings_subpage());
    assert_eq!(browser.unseen_release(), None);
}
