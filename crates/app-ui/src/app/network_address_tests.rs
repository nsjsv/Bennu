use std::path::PathBuf;

use desktop_linux::{LoginPrompt, MountQuestion};

use crate::model::BrowserLocation;

use super::*;

fn prompt() -> LoginPrompt {
    LoginPrompt {
        message: "Password required for share photos on nas".to_owned(),
        default_user: "guest".to_owned(),
        default_domain: "WORKGROUP".to_owned(),
        needs_username: true,
        needs_domain: true,
        anonymous_supported: true,
        saving_supported: true,
        rejected: false,
    }
}

fn host_key() -> MountQuestion {
    MountQuestion {
        message: "The identity of the remote computer (box) is unknown.".to_owned(),
        choices: vec!["Log In Anyway".to_owned(), "Cancel Login".to_owned()],
    }
}

fn opened(address: &str) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    drop(browser.open_network_address(NetworkTarget::parse(address).unwrap()));
    browser
}

fn attempt(browser: &FileBrowser) -> u64 {
    browser.network_address_attempts
}

fn send(browser: &mut FileBrowser, message: NetworkAddressMessage) {
    drop(browser.update(Message::NetworkAddress(message)));
}

/// 当前这次挂载的结果回来了。
fn mounted(browser: &mut FileBrowser, result: Result<NetworkArrival, NetworkAddressFailure>) {
    let id = attempt(browser);
    send(browser, NetworkAddressMessage::Mounted(id, result));
}

fn step(browser: &FileBrowser) -> &NetworkAddressStep {
    &browser.network_address.as_ref().expect("dialog open").step
}

#[test]
fn a_login_request_opens_the_login_form_with_the_user_from_the_address() {
    let mut browser = opened("sftp://ym@box/srv");
    assert_eq!(step(&browser), &NetworkAddressStep::Connecting);

    let id = attempt(&browser);
    send(
        &mut browser,
        NetworkAddressMessage::Mounted(id, Err(NetworkAddressFailure::Login(prompt()))),
    );

    let NetworkAddressStep::Login(form) = step(&browser) else {
        panic!("login form");
    };
    assert_eq!(form.username, "ym");
    assert_eq!(form.domain, "WORKGROUP");
    assert!(!form.can_submit(), "no password yet");
}

#[test]
fn submitting_the_login_mounts_again_with_it() {
    let mut browser = opened("smb://nas/photos");
    mounted(&mut browser, Err(NetworkAddressFailure::Login(prompt())));
    send(
        &mut browser,
        NetworkAddressMessage::UsernameChanged("ym".to_owned()),
    );
    send(
        &mut browser,
        NetworkAddressMessage::PasswordChanged(Passphrase::new("secret".to_owned())),
    );
    send(&mut browser, NetworkAddressMessage::RememberToggled(true));
    let before = attempt(&browser);

    send(&mut browser, NetworkAddressMessage::LoginSubmitted);

    let open = browser.network_address.as_ref().unwrap();
    assert_eq!(open.step, NetworkAddressStep::Connecting);
    assert_eq!(attempt(&browser), before + 1);
    assert!(matches!(
        &open.answers.login,
        Some(MountLogin::User { username: Some(user), password, retention: PassphraseRetention::Remember, .. })
            if user == "ym" && password == "secret"
    ));
}

#[test]
fn an_answered_question_and_a_later_login_are_both_kept() {
    let mut browser = opened("sftp://ym@box/srv");
    mounted(
        &mut browser,
        Err(NetworkAddressFailure::Question(host_key())),
    );
    send(&mut browser, NetworkAddressMessage::ChoiceSelected(0));
    mounted(&mut browser, Err(NetworkAddressFailure::Login(prompt())));
    send(
        &mut browser,
        NetworkAddressMessage::PasswordChanged(Passphrase::new("secret".to_owned())),
    );
    send(&mut browser, NetworkAddressMessage::LoginSubmitted);

    let answers = &browser.network_address.as_ref().unwrap().answers;
    assert_eq!(
        answers.question,
        Some(QuestionAnswer {
            question: host_key().message,
            choice: 0
        })
    );
    assert!(answers.login.is_some());
}

#[test]
fn connecting_opens_the_location_and_closes_the_dialog() {
    let mut browser = opened("smb://nas/photos");
    let mount = PathBuf::from("/run/user/1000/gvfs/smb-share:server=nas,share=photos");

    mounted(&mut browser, Ok(NetworkArrival::Folder(mount.clone())));

    assert!(browser.network_address.is_none());
    assert_eq!(browser.tab().current_directory(), Some(mount.as_path()));
}

#[test]
fn a_connected_computer_shows_its_shares_and_back_returns_to_the_folder() {
    let mut browser = opened("smb://nas");
    let before = browser.tab().location.clone();
    let NetworkTarget::Neighborhood(nas) = browser.network_address.as_ref().unwrap().target.clone()
    else {
        panic!("a computer is browsed");
    };

    mounted(&mut browser, Ok(NetworkArrival::Neighborhood(nas.clone())));

    assert!(browser.network_address.is_none());
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Network(nas.clone())
    );
    drop(browser.update(Message::Back));
    assert_eq!(browser.tab().location, before);
    drop(browser.update(Message::Forward));
    assert_eq!(browser.tab().location, BrowserLocation::Network(nas));

    // 电脑的上一级是整个局域网。
    drop(browser.update(Message::Toolbar(
        crate::app::toolbar::ToolbarMessage::Pressed(crate::shortcuts::ShortcutTarget::Builtin(
            crate::shortcuts::ShortcutAction::NavigateUp,
        )),
    )));
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Network(desktop_linux::NetworkNeighborhood::whole_network())
    );
}

#[test]
fn a_result_after_the_dialog_was_closed_does_not_open_anything() {
    let mut browser = opened("smb://nas/photos");
    let id = attempt(&browser);
    let before = browser.tab().current_directory().map(PathBuf::from);
    drop(browser.update(Message::DismissFloating));
    assert!(browser.network_address.is_none());

    send(
        &mut browser,
        NetworkAddressMessage::Mounted(
            id,
            Ok(NetworkArrival::Folder(PathBuf::from(
                "/run/user/1000/gvfs/x",
            ))),
        ),
    );

    assert_eq!(browser.tab().current_directory().map(PathBuf::from), before);
}

#[test]
fn typed_network_addresses_are_told_apart_from_paths() {
    use crate::app::path_suggestions::typed_network_address;
    assert!(matches!(
        typed_network_address(" smb://nas/photos "),
        Some(Ok(_))
    ));
    assert!(matches!(
        typed_network_address("mtp://phone/"),
        Some(Err(_))
    ));
    assert!(matches!(
        typed_network_address("smb://nas"),
        Some(Ok(NetworkTarget::Neighborhood(_)))
    ));
    for path in ["/home/ym", "~/Documents", "file:///home/ym", "docs/a://b"] {
        assert!(typed_network_address(path).is_none(), "{path}");
    }
}
