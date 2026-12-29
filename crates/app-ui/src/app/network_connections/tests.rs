use std::path::PathBuf;

use desktop_linux::{
    LoginPrompt, MountQuestion, MountedNetworkConnection, NetworkConnection, NetworkMountState,
};

use super::*;
use crate::app::network_address::{
    NetworkAddressFailure, NetworkAddressMessage, NetworkAddressStep, NetworkArrival,
};
use crate::config;
use crate::model::BrowserLocation;
use crate::network_connections::{NetworkConnectionEditorMode, NetworkConnectionMountCompletion};

fn connection() -> NetworkConnection {
    NetworkConnection::new(
        NetworkConnectionId::new("nas"),
        "NAS",
        NetworkProtocol::Smb,
        "smb://server/share",
    )
    .unwrap()
}

fn webdav_connection() -> NetworkConnection {
    NetworkConnection::new(
        NetworkConnectionId::new("webdav"),
        "WebDAV",
        NetworkProtocol::WebDav,
        "davs://webdav.123pan.cn/webdav",
    )
    .unwrap()
}

fn authenticated_smb_connection() -> NetworkConnection {
    NetworkConnection::new_with_username(
        NetworkConnectionId::new("smb-auth"),
        "SMB Auth",
        NetworkProtocol::Smb,
        "smb://server/share",
        Some("smbtest".to_owned()),
    )
    .unwrap()
}

fn browser_with_connection() -> (FileBrowser, NetworkConnectionId) {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let connection = connection();
    let id = connection.id.clone();
    browser.network_connections =
        crate::network_connections::NetworkConnectionState::from_connections(vec![connection]);
    (browser, id)
}

fn browser_with_webdav_connection() -> (FileBrowser, NetworkConnectionId) {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let connection = webdav_connection();
    let id = connection.id.clone();
    browser.network_connections =
        crate::network_connections::NetworkConnectionState::from_connections(vec![connection]);
    (browser, id)
}

fn browser_with_authenticated_smb_connection() -> (FileBrowser, NetworkConnectionId) {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let connection = authenticated_smb_connection();
    let id = connection.id.clone();
    browser.network_connections =
        crate::network_connections::NetworkConnectionState::from_connections(vec![connection]);
    (browser, id)
}

fn first_saved_config_connection(browser: &FileBrowser) -> &NetworkConnection {
    &browser
        .user_config
        .network_connections
        .first()
        .expect("saved connection")
        .connection
}

fn mounted_connection(connection: NetworkConnection, mount_path: &str) -> MountedNetworkConnection {
    MountedNetworkConnection {
        connection,
        mount_path: PathBuf::from(mount_path),
    }
}

/// 点了连接，挂载的结果回来了。
fn mount_finished(
    browser: &mut FileBrowser,
    id: &NetworkConnectionId,
    completion: NetworkConnectionMountCompletion,
    failure: NetworkAddressFailure,
) {
    let connection = browser.network_connections.connection(id).unwrap().clone();
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::MountFinished(
            connection,
            completion,
            Err(failure),
        )),
    );
}

/// 服务器说要登录；`rejected` 是刚给的那个密码不对。
fn login_wanted(rejected: bool) -> NetworkAddressFailure {
    NetworkAddressFailure::Login(LoginPrompt {
        message: "Password required for nas".to_owned(),
        default_user: String::new(),
        default_domain: String::new(),
        needs_username: true,
        needs_domain: false,
        anonymous_supported: false,
        saving_supported: true,
        rejected,
    })
}

fn open_missing_credentials_editor(browser: &mut FileBrowser, id: &NetworkConnectionId) {
    let completion = NetworkConnectionMountCompletion::NavigateToMount;
    mount_finished(browser, id, completion, login_wanted(false));
}

/// 点一下，填上密码，去连。
fn connect_with_a_password(browser: &mut FileBrowser, id: &NetworkConnectionId) {
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::Pressed(id.clone())));
    open_missing_credentials_editor(browser, id);
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorPasswordChanged("secret-password".to_owned()),
    ));
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));
}

fn state_of<'a>(browser: &'a FileBrowser, id: &NetworkConnectionId) -> &'a NetworkMountState {
    &browser.network_connections.entry(id).unwrap().state
}

#[test]
fn add_network_connection_editor_starts_with_empty_uri() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::AddRequested));

    let editor = browser
        .network_connection_editor
        .as_ref()
        .expect("network connection editor");
    assert_eq!(editor.mode, NetworkConnectionEditorMode::Add);
    assert_eq!(editor.protocol, NetworkProtocol::Smb);
    assert!(editor.uri.is_empty());
}

#[test]
fn saving_bare_smb_connection_prefixes_smb_scheme() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::AddRequested));
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorLabelChanged(
            "NAS".to_owned(),
        )),
    );
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorUriChanged(
            "server/share".to_owned(),
        )),
    );
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    let saved_connection = first_saved_config_connection(&browser);
    assert_eq!(saved_connection.protocol, NetworkProtocol::Smb);
    assert_eq!(saved_connection.uri, "smb://server/share");
    assert!(browser.network_connection_editor.is_none());
}

#[test]
fn add_editor_saves_auto_connect_preference() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::AddRequested));
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorAutoConnectToggled(true),
    ));
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorUriChanged(
            "server/share".to_owned(),
        )),
    );
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    let saved = browser
        .user_config
        .network_connections
        .first()
        .expect("saved connection");
    assert!(saved.auto_connect);
    assert!(browser
        .network_connections
        .auto_connect_for(&saved.connection.id));
}

#[test]
fn edit_editor_updates_auto_connect_preference() {
    let (mut browser, id) = browser_with_connection();

    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::ActionSelected(
            id.clone(),
            SidebarNetworkConnectionAction::Edit,
        )),
    );
    assert!(
        !browser
            .network_connection_editor
            .as_ref()
            .expect("edit editor")
            .auto_connect
    );
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorAutoConnectToggled(true),
    ));
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    assert!(browser.network_connections.auto_connect_for(&id));
    assert!(browser.user_config.network_connections[0].auto_connect);
}

#[test]
fn edit_editor_disables_auto_connect_preference() {
    let (mut browser, id) = browser_with_connection();
    browser.network_connections.entries[0].auto_connect = true;
    browser.user_config.network_connections = browser.network_connections.saved_connections();

    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::ActionSelected(
            id.clone(),
            SidebarNetworkConnectionAction::Edit,
        )),
    );
    assert!(
        browser
            .network_connection_editor
            .as_ref()
            .expect("edit editor")
            .auto_connect
    );
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorAutoConnectToggled(false),
    ));
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    assert!(!browser.network_connections.auto_connect_for(&id));
    assert!(!browser.user_config.network_connections[0].auto_connect);
    assert!(browser
        .network_connections
        .auto_connect_connections()
        .is_empty());
}

#[test]
fn connect_editor_preserves_auto_connect_preference() {
    let (mut browser, id) = browser_with_authenticated_smb_connection();
    browser.network_connections.entries[0].auto_connect = true;
    browser.user_config.network_connections = browser.network_connections.saved_connections();

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::Pressed(id.clone())));
    open_missing_credentials_editor(&mut browser, &id);
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorPasswordChanged("secret-password".to_owned()),
    ));
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    assert!(browser.network_connections.auto_connect_for(&id));
    assert!(browser.user_config.network_connections[0].auto_connect);
}

#[test]
fn saving_bare_smb_server_without_share_keeps_platform_validation() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::AddRequested));
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorUriChanged(
            "server".to_owned(),
        )),
    );
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    assert!(browser.user_config.network_connections.is_empty());
    assert!(browser
        .network_connection_editor
        .as_ref()
        .and_then(|editor| editor.error.as_deref())
        .is_some_and(|error| error.contains("smb://computer/share")));
}

#[test]
fn saving_bare_webdav_connection_prefixes_https_for_platform_normalization() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::AddRequested));
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorProtocolSelected(NetworkProtocol::WebDav),
    ));
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorLabelChanged(
            "Docs".to_owned(),
        )),
    );
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorUriChanged(
            "example.test/docs".to_owned(),
        )),
    );
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    let saved_connection = first_saved_config_connection(&browser);
    assert_eq!(saved_connection.protocol, NetworkProtocol::WebDav);
    assert_eq!(saved_connection.uri, "davs://example.test/docs");
    assert!(browser.network_connection_editor.is_none());
}

#[test]
fn saving_explicit_webdav_scheme_preserves_scheme_semantics() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::AddRequested));
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorProtocolSelected(NetworkProtocol::WebDav),
    ));
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorUriChanged(
            "http://example.test/docs".to_owned(),
        )),
    );
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    let saved_connection = first_saved_config_connection(&browser);
    assert_eq!(saved_connection.uri, "dav://example.test/docs");
}

#[test]
fn saving_explicit_smb_scheme_preserves_scheme() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::AddRequested));
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorUriChanged(
            "smb://server/share".to_owned(),
        )),
    );
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    let saved_connection = first_saved_config_connection(&browser);
    assert_eq!(saved_connection.uri, "smb://server/share");
}

#[test]
fn saving_bare_sftp_connection_prefixes_sftp_scheme() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::AddRequested));
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorProtocolSelected(NetworkProtocol::Sftp),
    ));
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorLabelChanged(
            "SFTP".to_owned(),
        )),
    );
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorUriChanged(
            "example.test/srv/share".to_owned(),
        )),
    );
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    let saved_connection = first_saved_config_connection(&browser);
    assert_eq!(saved_connection.protocol, NetworkProtocol::Sftp);
    assert_eq!(saved_connection.uri, "sftp://example.test/srv/share");
    assert!(browser.network_connection_editor.is_none());
}

#[test]
fn saving_explicit_sftp_scheme_preserves_scheme() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::AddRequested));
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorProtocolSelected(NetworkProtocol::Sftp),
    ));
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorUriChanged(
            "sftp://example.test/srv/share".to_owned(),
        )),
    );
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    let saved_connection = first_saved_config_connection(&browser);
    assert_eq!(saved_connection.uri, "sftp://example.test/srv/share");
}

#[test]
fn saving_bare_webdav_credentials_keeps_password_out_of_config() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::AddRequested));
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorProtocolSelected(NetworkProtocol::WebDav),
    ));
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorUriChanged(
            "example.test/docs".to_owned(),
        )),
    );
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorUsernameChanged("user@example.com".to_owned()),
    ));
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorPasswordChanged("secret-password".to_owned()),
    ));
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));

    let saved_connection = first_saved_config_connection(&browser);
    assert_eq!(
        saved_connection.uri,
        "davs://user%40example.com@example.test/docs"
    );
    assert!(!saved_connection.uri.contains("secret-password"));
    assert!(!browser
        .user_config
        .network_connections
        .iter()
        .any(|saved| saved.connection.uri.contains("secret-password")));
}

#[test]
fn pressing_mounted_network_connection_navigates_to_mount_path() {
    let (mut browser, id) = browser_with_connection();
    let mount_path = PathBuf::from("/run/user/1000/gvfs/smb-share:server=server,share=share");
    browser.network_connections.accept_loaded(vec![(
        id.clone(),
        NetworkMountState::Mounted(mount_path.clone()),
    )]);

    let command = browser.handle_network_connection_message(NetworkConnectionMessage::Pressed(id));
    drop(command);

    assert_eq!(browser.tab().current_directory().unwrap(), mount_path);
    assert!(browser.network_connections.pending_actions.is_empty());
}

/// 对方没开机、没网时连不上，存着的密码还是对的：留着，下次接着用。密码真被拒了才忘掉。
#[test]
fn only_a_refused_password_is_forgotten() {
    use NetworkConnectionMountCompletion::{NavigateToMount, RefreshOnly};
    for completion in [NavigateToMount, RefreshOnly] {
        for (failure, kept) in [
            (
                NetworkAddressFailure::Failed("No route to host".to_owned()),
                true,
            ),
            (
                NetworkAddressFailure::Refused("Permission denied".to_owned()),
                false,
            ),
            (login_wanted(true), false),
        ] {
            let (mut browser, id) = browser_with_authenticated_smb_connection();
            connect_with_a_password(&mut browser, &id);
            mount_finished(&mut browser, &id, completion, failure);
            let remembered = browser.network_connections.remembered_credentials(&id);
            assert_eq!(remembered.is_some(), kept);
        }
    }
}

/// 点了连接，服务器说要登录才问；密码不对时说明白再问一次。
#[test]
fn the_password_is_asked_for_when_the_server_wants_one() {
    let (mut browser, id) = browser_with_authenticated_smb_connection();
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::Pressed(id.clone())));
    assert!(
        browser.network_connection_editor.is_none(),
        "还没问过服务器"
    );
    open_missing_credentials_editor(&mut browser, &id);
    let editor = browser.network_connection_editor.as_ref().unwrap();
    assert_eq!(editor.mode, NetworkConnectionEditorMode::Connect);
    assert_eq!(editor.error, None);

    let completion = NetworkConnectionMountCompletion::NavigateToMount;
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorPasswordChanged("wrong".to_owned()),
    ));
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));
    mount_finished(&mut browser, &id, completion, login_wanted(true));
    let editor = browser.network_connection_editor.as_ref().unwrap();
    assert!(editor.error.is_some());
}

/// 问密码的框按了取消：没在连了，侧栏不再写「连接中」。
#[test]
fn giving_up_on_the_password_stops_connecting() {
    let (mut browser, id) = browser_with_webdav_connection();
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::Pressed(id.clone())));
    assert!(matches!(
        state_of(&browser, &id),
        NetworkMountState::Connecting
    ));
    open_missing_credentials_editor(&mut browser, &id);
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorCanceled));
    assert!(matches!(
        state_of(&browser, &id),
        NetworkMountState::Disconnected
    ));
    assert!(browser.network_connections.pending_actions.is_empty());
}

/// 第一次连一台 SFTP 服务器要确认是不是它：问用户，答了带着原来的密码接着连，连上了就是这个连接连上了。
#[test]
fn a_question_from_the_server_is_put_to_the_user_and_then_it_connects() {
    let (mut browser, id) = browser_with_authenticated_smb_connection();
    connect_with_a_password(&mut browser, &id);
    let question = MountQuestion {
        message: "The identity of the remote computer is unknown.".to_owned(),
        choices: vec!["Log In Anyway".to_owned(), "Cancel Login".to_owned()],
    };
    let completion = NetworkConnectionMountCompletion::NavigateToMount;
    let asked = NetworkAddressFailure::Question(question.clone());
    mount_finished(&mut browser, &id, completion, asked);
    let open = browser.network_address.as_ref().expect("问用户");
    assert_eq!(open.step, NetworkAddressStep::Question(question));
    assert!(matches!(
        state_of(&browser, &id),
        NetworkMountState::Disconnected
    ));

    let answer = NetworkAddressMessage::ChoiceSelected(0);
    drop(browser.update(Message::NetworkAddress(answer)));
    let answers = &browser.network_address.as_ref().unwrap().answers;
    assert!(answers.login.is_some() && answers.question.is_some());

    let mount = PathBuf::from("/run/user/1000/gvfs/sftp:host=server");
    let arrived = NetworkAddressMessage::Mounted(
        browser.network_address_attempts,
        Ok(NetworkArrival::Folder(mount.clone())),
    );
    drop(browser.update(Message::NetworkAddress(arrived)));
    assert!(browser.network_address.is_none());
    assert_eq!(browser.tab().current_directory().unwrap(), mount);
    assert!(matches!(state_of(&browser, &id), NetworkMountState::Mounted(path) if *path == mount));
}

/// 正连着时再点（双击）不再连一遍。
#[test]
fn pressing_again_while_connecting_does_not_connect_twice() {
    let (mut browser, id) = browser_with_connection();
    let mut press = || {
        let pressed = NetworkConnectionMessage::Pressed(id.clone());
        browser.handle_network_connection_message(pressed).units()
    };
    assert_eq!((press(), press()), (1, 0));
}

#[test]
fn editing_remote_identity_clears_remembered_password() {
    let (mut browser, id) = browser_with_authenticated_smb_connection();

    drop(browser.handle_network_connection_message(NetworkConnectionMessage::Pressed(id.clone())));
    open_missing_credentials_editor(&mut browser, &id);
    drop(browser.handle_network_connection_message(
        NetworkConnectionMessage::EditorPasswordChanged("secret-password".to_owned()),
    ));
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));
    let current_connection = browser.network_connections.connection(&id).unwrap().clone();
    browser
        .network_connections
        .accept_unmounted(&current_connection);

    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::ActionSelected(
            id.clone(),
            SidebarNetworkConnectionAction::Edit,
        )),
    );
    drop(
        browser.handle_network_connection_message(NetworkConnectionMessage::EditorUriChanged(
            "other/share".to_owned(),
        )),
    );
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::EditorSaved));
    drop(browser.handle_network_connection_message(NetworkConnectionMessage::Pressed(id.clone())));
    open_missing_credentials_editor(&mut browser, &id);

    assert!(matches!(
        browser
            .network_connection_editor
            .as_ref()
            .map(|editor| editor.mode),
        Some(NetworkConnectionEditorMode::Connect)
    ));
}

#[test]
fn pressing_disconnected_webdav_connection_opens_connect_editor() {
    let (mut browser, id) = browser_with_webdav_connection();

    let command =
        browser.handle_network_connection_message(NetworkConnectionMessage::Pressed(id.clone()));
    drop(command);
    open_missing_credentials_editor(&mut browser, &id);

    assert!(browser.network_connections.pending_actions.is_empty());
    assert!(matches!(
        browser
            .network_connection_editor
            .as_ref()
            .map(|editor| editor.mode),
        Some(NetworkConnectionEditorMode::Connect)
    ));
}

#[test]
fn mount_failure_sets_global_error_and_entry_error() {
    let (mut browser, id) = browser_with_connection();

    let command =
        browser.handle_network_connection_message(NetworkConnectionMessage::MountFinished(
            browser.network_connections.connection(&id).unwrap().clone(),
            NetworkConnectionMountCompletion::NavigateToMount,
            Err(NetworkAddressFailure::Failed(
                "authentication failed".to_owned(),
            )),
        ));
    drop(command);

    assert_eq!(
        browser.current_error(),
        Some("Could not connect network location: authentication failed")
    );
    assert!(matches!(
        browser.network_connections.entry(&id).map(|entry| &entry.state),
        Some(NetworkMountState::Error(error)) if error == "authentication failed"
    ));
}

#[test]
fn refresh_only_mount_success_does_not_navigate() {
    let (mut browser, id) = browser_with_connection();
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/home/user"));
    let mounted = mounted_connection(
        connection(),
        "/run/user/1000/gvfs/smb-share:server=server,share=share",
    );

    let command =
        browser.handle_network_connection_message(NetworkConnectionMessage::MountFinished(
            mounted.connection.clone(),
            NetworkConnectionMountCompletion::RefreshOnly,
            Ok(mounted),
        ));
    drop(command);

    assert_eq!(
        browser.tab().current_directory().unwrap(),
        PathBuf::from("/home/user")
    );
    assert!(matches!(
        browser.network_connections.entry(&id).map(|entry| &entry.state),
        Some(NetworkMountState::Mounted(path))
            if path == &PathBuf::from("/run/user/1000/gvfs/smb-share:server=server,share=share")
    ));
}

#[test]
fn connections_saved_elsewhere_keep_the_mount_state_of_the_same_connection() {
    let mut state =
        crate::network_connections::NetworkConnectionState::from_connections(vec![connection()]);
    let mount = PathBuf::from("/run/user/1000/gvfs/smb-share:server=server,share=share");
    state.entries[0].state = NetworkMountState::Mounted(mount.clone());
    let mut renamed = connection();
    renamed.label = "NAS at home".to_owned();

    state.adopt_saved_connections(vec![
        crate::network_connections::SavedNetworkConnection::new(renamed, true),
        crate::network_connections::SavedNetworkConnection::new(webdav_connection(), false),
    ]);

    assert_eq!(state.entries[0].mount_path(), Some(mount.as_path()));
    assert_eq!(state.entries[0].connection.label, "NAS at home");
    assert!(state.entries[0].auto_connect);
    assert!(matches!(
        state.entries[1].state,
        NetworkMountState::Disconnected
    ));
}

/// 连着、但没保存的位置：右键「保存到网络」后变成侧栏里保存的连接，名字用挂载的名字。
#[test]
fn saving_an_unsaved_location_adds_it_to_the_saved_connections() {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let mounted = desktop_linux::MountedNetworkLocation {
        location: desktop_linux::NetworkLocation::parse("smb://nas/movies").unwrap(),
        label: "movies on nas".to_owned(),
        path: std::path::PathBuf::from("/run/user/1000/gvfs/smb-share:server=nas,share=movies"),
    };
    browser.network_connections.unsaved = vec![mounted.clone()];

    drop(browser.update(Message::NetworkConnection(
        NetworkConnectionMessage::UnsavedSaveRequested(mounted),
    )));

    let saved = browser.network_connections.connections();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].uri, "smb://nas/movies");
    assert_eq!(saved[0].label, "movies on nas");
    assert_eq!(browser.user_config.network_connections.len(), 1);
}
