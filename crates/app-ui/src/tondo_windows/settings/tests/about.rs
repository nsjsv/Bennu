//! 「关于」里的更新：查得怎么样写在哪，点了做什么。

use std::time::{Duration, SystemTime};

use semver::Version;

use super::*;
use crate::app::updates::{UpdateCheck, UpdateMessage};
use crate::config::UpdateLastCheck;

#[test]
fn about_says_how_the_check_went_and_leads_to_the_new_release() {
    let mut browser = browser_on(SettingsCategory::About);
    let mut window = open(&browser);
    let check = window.words("Check for Updates");
    window.click(check);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::Update(UpdateMessage::CheckRequested)]
    ));
    browser.update_check = UpdateCheck::Failed("offline".to_owned());
    window.show(&browser);
    window.words("Could not check for updates: offline");

    let latest = Version::new(99, 0, 0);
    let mut config = crate::config::default_user_config();
    config.updates.last_check = Some(UpdateLastCheck {
        at: SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000),
        latest: latest.clone(),
    });
    let mut browser = browser_with_settings(config);
    browser.selected_settings_category = SettingsCategory::About;
    window.show(&browser);
    let newer = window.words("Version 99.0.0 is available");
    window.click(newer);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::Update(UpdateMessage::ReleasePageRequested(version))] if *version == latest
        ),
        "{sent:?}"
    );
    let toggle = window.spots(Role::Switch)[0];
    window.click(toggle);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::Update(UpdateMessage::AutomaticToggled)]
    ));
}
