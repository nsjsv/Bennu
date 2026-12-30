use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use gio::glib::prelude::ToValue;
use gio::prelude::{MountOperationExt, ObjectExt};
use tempfile::tempdir;

fn connection(protocol: NetworkProtocol, uri: &str) -> NetworkConnection {
    NetworkConnection::new(NetworkConnectionId::new("id"), "", protocol, uri).unwrap()
}

#[test]
fn accepts_supported_network_uris_without_passwords() {
    assert!(validate_network_connection_uri(NetworkProtocol::Smb, "smb://server/share").is_ok());
    assert!(validate_network_connection_uri(
        NetworkProtocol::WebDav,
        "davs://user@example.test/docs"
    )
    .is_ok());
    assert!(
        validate_network_connection_uri(NetworkProtocol::WebDav, "dav://example.test/docs").is_ok()
    );
    assert!(validate_network_connection_uri(
        NetworkProtocol::WebDav,
        "https://user@example.test/docs"
    )
    .is_ok());
    assert!(validate_network_connection_uri(
        NetworkProtocol::Sftp,
        "sftp://user@example.test/srv/docs"
    )
    .is_ok());
    assert!(validate_network_connection_uri(NetworkProtocol::Sftp, "sftp://example.test").is_ok());
}

#[test]
fn normalizes_webdav_http_schemes_to_gvfs_mount_schemes() {
    let connection = NetworkConnection::new(
        NetworkConnectionId::new("docs"),
        "",
        NetworkProtocol::WebDav,
        "https://user@example.test/docs/",
    )
    .unwrap();

    assert_eq!(connection.uri, "davs://user@example.test/docs");
    assert!(connection
        .location()
        .matches_mounted_uri("https://user@example.test/docs/"));
}

#[test]
fn issue_smb_uri_preserves_port_path_and_username() {
    let uri = "smb://192.168.0.75:4415/Users/lsf/Documents/WXWork/1688853099616558/Cache";
    let with_user = "smb://lsf@192.168.0.75:4415/Users/lsf/Documents/WXWork/1688853099616558/Cache";
    let credentials = NetworkMountCredentials::new(Some("lsf".to_owned()), "secret");

    for suffix in ["", "/"] {
        let share = connection(NetworkProtocol::Smb, &format!("{uri}{suffix}"));
        assert_eq!(mount_uri_for_credentials(&share, None).unwrap(), uri);
        assert_eq!(
            mount_uri_for_credentials(&share, Some(&credentials)).unwrap(),
            with_user
        );
        let saved = connection(NetworkProtocol::Smb, &format!("{with_user}{suffix}"));
        assert_eq!(mount_uri_for_credentials(&saved, None).unwrap(), with_user);
    }
}

#[test]
fn new_with_username_saves_username_without_password() {
    let connection = NetworkConnection::new_with_username(
        NetworkConnectionId::new("docs"),
        "",
        NetworkProtocol::WebDav,
        "https://webdav.123pan.cn/webdav",
        Some("user@example.com".to_owned()),
    )
    .unwrap();

    assert_eq!(
        connection.uri,
        "davs://user%40example.com@webdav.123pan.cn/webdav"
    );
    assert_eq!(connection.username().as_deref(), Some("user@example.com"));
    assert_eq!(
        connection.uri_without_username(),
        "davs://webdav.123pan.cn/webdav"
    );
}

#[test]
fn mount_uri_for_credentials_adds_username_without_password() {
    let connection = NetworkConnection::new(
        NetworkConnectionId::new("docs"),
        "",
        NetworkProtocol::WebDav,
        "davs://webdav.123pan.cn/webdav",
    )
    .unwrap();
    let credentials =
        NetworkMountCredentials::new(Some("user@example.com".to_owned()), "secret-password");

    let mount_uri = mount_uri_for_credentials(&connection, Some(&credentials)).unwrap();

    assert_eq!(
        mount_uri,
        "davs://user%40example.com@webdav.123pan.cn/webdav"
    );
    assert!(!mount_uri.contains("secret-password"));
}

#[test]
fn mount_uri_for_credentials_requires_username_when_password_is_provided() {
    let connection = NetworkConnection::new(
        NetworkConnectionId::new("docs"),
        "",
        NetworkProtocol::WebDav,
        "davs://webdav.123pan.cn/webdav",
    )
    .unwrap();
    let credentials = NetworkMountCredentials::new(None, "secret-password");

    let error = mount_uri_for_credentials(&connection, Some(&credentials)).unwrap_err();

    assert!(matches!(
        error,
        NetworkMountError::InvalidUri {
            reason: InvalidNetworkAddress::UsernameNeeded,
            ..
        }
    ));
}

#[test]
fn network_mount_credentials_debug_redacts_password() {
    let credentials = NetworkMountCredentials::new(Some("user".to_owned()), "secret-password");
    let debug = format!("{credentials:?}");

    assert!(debug.contains("<redacted>"));
    assert!(!debug.contains("secret-password"));
}

#[test]
fn rejects_unsupported_or_password_network_uris() {
    assert!(validate_network_connection_uri(NetworkProtocol::Smb, "ftp://server/share").is_err());
    assert!(validate_network_connection_uri(NetworkProtocol::Smb, "smb:///share").is_err());
    assert!(validate_network_connection_uri(NetworkProtocol::Smb, "smb://server").is_err());
    assert!(validate_network_connection_uri(
        NetworkProtocol::WebDav,
        "davs://user:secret@host/docs"
    )
    .is_err());
    assert!(validate_network_connection_uri(
        NetworkProtocol::Sftp,
        "sftp://user:secret@host/srv/docs"
    )
    .is_err());
    assert!(validate_network_connection_uri(NetworkProtocol::Sftp, "ssh://host/srv/docs").is_err());
}

#[test]
fn sftp_mounted_uri_matches_host_and_user_without_remote_path() {
    let connection = connection(NetworkProtocol::Sftp, "sftp://ym@server/srv/share");

    assert!(connection
        .location()
        .matches_mounted_uri("sftp://ym@server/"));
    assert!(!connection
        .location()
        .matches_mounted_uri("sftp://other@server/"));
}

#[test]
fn smb_connections_in_a_subdirectory_match_the_share_mount() {
    let connection = connection(
        NetworkProtocol::Smb,
        "smb://lsf@192.168.0.75:4415/Users/lsf/Documents/WXWork/1688853099616558/Cache/File/2026-12",
    );
    let location = connection.location();

    assert!(location.matches_mounted_uri("smb://lsf@192.168.0.75:4415/Users/"));
    assert!(location.matches_mounted_uri("smb://lsf@192.168.0.75:4415/users"));
    assert!(!location.matches_mounted_uri("smb://lsf@192.168.0.75:4415/Other/"));
    assert!(!location.matches_mounted_uri("smb://lsf@192.168.0.75:445/Users/"));
    assert!(!location.matches_mounted_uri("smb://lsf@192.168.0.76:4415/Users/"));
    assert!(!location.matches_mounted_uri("smb://other@192.168.0.75:4415/Users/"));
    assert!(!location.matches_mounted_uri("smb://192.168.0.75:4415/Users/"));

    let typed_as_is = NetworkLocation::parse("smb://lsf@nas/影音/电影").unwrap();
    assert!(typed_as_is.matches_mounted_uri("smb://lsf@nas/%E5%BD%B1%E9%9F%B3"));
    let bare_percent = NetworkLocation::parse("smb://lsf@nas/50%折扣").unwrap();
    assert!(bare_percent.matches_mounted_uri("smb://lsf@nas/50%25%E6%8A%98%E6%89%A3"));
}

/// 从子文件夹连的 WebDAV，GVfs 报的是最外面那层能看的文件夹，中文、空格写成百分号编码。
#[test]
fn webdav_connections_in_a_subdirectory_match_the_mount_around_them() {
    let connection = connection(
        NetworkProtocol::WebDav,
        "http://u@nas:8099/remote/影音/电影 2024",
    );
    let location = connection.location();

    assert!(location.matches_mounted_uri("dav://u@nas:8099/remote"));
    assert!(location.matches_mounted_uri("dav://u@nas:8099/remote/%E5%BD%B1%E9%9F%B3"));
    assert!(location.matches_mounted_uri("dav://u@nas:8099/"));
    assert!(!location.matches_mounted_uri("dav://u@nas:8099/remote/docs"));
    assert!(!location.matches_mounted_uri("dav://u@nas:8099/rem"));
    assert!(!location.matches_mounted_uri("davs://u@nas:8099/remote"));
    assert!(!location.matches_mounted_uri("dav://other@nas:8099/remote"));
}

#[test]
fn ftp_and_nfs_connections_validate_and_match_their_server_mount() {
    assert!(
        validate_network_connection_uri(NetworkProtocol::Ftp, "ftp://files.example.test/pub")
            .is_ok()
    );
    assert!(validate_network_connection_uri(
        NetworkProtocol::Ftp,
        "ftps://user@files.example.test"
    )
    .is_ok());
    assert!(
        validate_network_connection_uri(NetworkProtocol::Nfs, "nfs://nas/export/media").is_ok()
    );
    assert!(validate_network_connection_uri(NetworkProtocol::Ftp, "nfs://nas/export").is_err());
    assert!(validate_network_connection_uri(NetworkProtocol::Nfs, "ftp://nas/export").is_err());

    // 这两种也是整台服务器挂成一个挂载：同一台机器、同一个用户就算连上了。
    let ftp = connection(NetworkProtocol::Ftp, "ftp://user@files/pub/docs");
    assert!(ftp.location().matches_mounted_uri("ftp://user@files/"));
    assert!(!ftp.location().matches_mounted_uri("ftp://other@files/"));
    assert!(!ftp.location().matches_mounted_uri("sftp://user@files/"));
    let nfs = connection(NetworkProtocol::Nfs, "nfs://nas/export/media");
    assert!(nfs.location().matches_mounted_uri("nfs://nas/"));
    assert!(NetworkLocation::parse("ftps://files/").is_ok());
    assert!(NetworkLocation::parse("nfs://nas/export").is_ok());
}

#[test]
fn every_protocol_round_trips_through_its_config_value() {
    for protocol in NetworkProtocol::ALL {
        assert_eq!(
            NetworkProtocol::from_config_value(protocol.config_value()),
            Some(protocol)
        );
        assert!(validate_network_connection_uri(
            protocol,
            &format!("{}host/share", protocol.uri_prefix())
        )
        .is_ok());
    }
}

fn user_login() -> MountLogin {
    MountLogin::User {
        username: Some("ym".to_owned()),
        domain: None,
        password: "secret-password".to_owned(),
        retention: PassphraseRetention::Forget,
    }
}

use super::answers::{login_reply, mount_operation, LoginReply, UnansweredPrompt};
use crate::gio_runtime::run_on_gio_thread;

fn provided(
    reply: LoginReply,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    bool,
    gio::PasswordSave,
) {
    match reply {
        LoginReply::Provide {
            username,
            domain,
            password,
            anonymous,
            save,
        } => (username, domain, password, anonymous, save),
        LoginReply::Decline(prompt) => panic!("declined: {prompt:?}"),
    }
}

#[test]
fn login_reply_fills_only_what_gvfs_asks_for() {
    let all = gio::AskPasswordFlags::NEED_USERNAME
        | gio::AskPasswordFlags::NEED_DOMAIN
        | gio::AskPasswordFlags::NEED_PASSWORD;
    // SMB 问域时用服务端给的默认域。
    assert_eq!(
        provided(login_reply(
            Some(&user_login()),
            false,
            "",
            "guest",
            "WORKGROUP",
            all
        )),
        (
            Some("ym".to_owned()),
            Some("WORKGROUP".to_owned()),
            Some("secret-password".to_owned()),
            false,
            gio::PasswordSave::Never
        )
    );
    let only_password = provided(login_reply(
        Some(&user_login()),
        false,
        "",
        "guest",
        "WORKGROUP",
        gio::AskPasswordFlags::NEED_PASSWORD,
    ));
    assert_eq!(only_password.0, None);
    assert_eq!(only_password.1, None);
    let without_username = MountLogin::User {
        username: None,
        domain: None,
        password: "secret-password".to_owned(),
        retention: PassphraseRetention::Forget,
    };
    assert_eq!(
        provided(login_reply(
            Some(&without_username),
            false,
            "",
            "guest",
            "",
            all
        ))
        .0,
        Some("guest".to_owned())
    );
}

#[test]
fn a_remembered_password_is_handed_to_the_keyring_only_where_saving_is_supported() {
    let remember = MountLogin::User {
        username: Some("ym".to_owned()),
        domain: None,
        password: "secret-password".to_owned(),
        retention: PassphraseRetention::Remember,
    };
    let flags = gio::AskPasswordFlags::NEED_PASSWORD;
    assert_eq!(
        provided(login_reply(Some(&remember), false, "", "", "", flags)).4,
        gio::PasswordSave::Never
    );
    assert_eq!(
        provided(login_reply(
            Some(&remember),
            false,
            "",
            "",
            "",
            flags | gio::AskPasswordFlags::SAVING_SUPPORTED
        ))
        .4,
        gio::PasswordSave::Permanently
    );
}

#[test]
fn anonymous_login_is_used_only_where_the_server_allows_it() {
    let flags = gio::AskPasswordFlags::NEED_PASSWORD;
    assert!(matches!(
        login_reply(Some(&MountLogin::Anonymous), false, "", "", "", flags),
        LoginReply::Decline(prompt) if !prompt.anonymous_supported
    ));
    assert!(
        provided(login_reply(
            Some(&MountLogin::Anonymous),
            false,
            "",
            "",
            "",
            flags | gio::AskPasswordFlags::ANONYMOUS_SUPPORTED
        ))
        .3
    );
}

#[test]
fn without_an_answer_the_login_prompt_goes_back_to_the_user() {
    let flags = gio::AskPasswordFlags::NEED_USERNAME
        | gio::AskPasswordFlags::NEED_PASSWORD
        | gio::AskPasswordFlags::ANONYMOUS_SUPPORTED;
    let LoginReply::Decline(prompt) = login_reply(
        None,
        false,
        "Password required for share photos",
        "guest",
        "WG",
        flags,
    ) else {
        panic!("nothing to answer with");
    };
    assert_eq!(
        prompt,
        LoginPrompt {
            message: "Password required for share photos".to_owned(),
            default_user: "guest".to_owned(),
            default_domain: "WG".to_owned(),
            needs_username: true,
            needs_domain: false,
            anonymous_supported: true,
            saving_supported: false,
            rejected: false,
        }
    );
    // 给过一次又问：刚给的被拒了。
    assert!(matches!(
        login_reply(Some(&user_login()), true, "", "", "", flags),
        LoginReply::Decline(prompt) if prompt.rejected
    ));
}

#[tokio::test]
async fn mount_operation_answers_the_first_login_request_and_declines_the_rest() {
    run_on_gio_thread(|| async {
        let unanswered = Rc::new(RefCell::new(None));
        let operation = mount_operation(
            MountAnswers {
                login: Some(user_login()),
                question: None,
            },
            unanswered.clone(),
        );
        let replies = Rc::new(RefCell::new(Vec::new()));
        let recorded = replies.clone();
        operation.connect_reply(move |_, result| recorded.borrow_mut().push(result));
        let ask = || {
            operation.emit_by_name::<()>(
                "ask-password",
                &[
                    &"Password required",
                    &"guest",
                    &"WORKGROUP",
                    &gio::AskPasswordFlags::NEED_PASSWORD,
                ],
            )
        };

        ask();
        assert_eq!(operation.password().as_deref(), Some("secret-password"));
        assert_eq!(*unanswered.borrow(), None);
        ask();

        assert_eq!(
            *replies.borrow(),
            [
                gio::MountOperationResult::Handled,
                gio::MountOperationResult::Aborted
            ]
        );
        assert!(matches!(
            &*unanswered.borrow(),
            Some(UnansweredPrompt::Login(prompt)) if prompt.rejected
        ));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn questions_are_answered_only_with_the_users_choice_for_that_question() {
    run_on_gio_thread(|| async {
        let question = "The identity of the remote computer is unknown.";
        let ask = |answers: MountAnswers| {
            let unanswered = Rc::new(RefCell::new(None));
            let operation = mount_operation(answers, unanswered.clone());
            let replies = Rc::new(RefCell::new(Vec::new()));
            let recorded = replies.clone();
            operation.connect_reply(move |_, result| recorded.borrow_mut().push(result));
            operation.emit_by_name::<()>(
                "ask-question",
                &[
                    &question,
                    &glib::StrV::from(["Log In Anyway", "Cancel Login"]).to_value(),
                ],
            );
            let replies = replies.borrow().clone();
            (replies, operation.choice(), unanswered.take())
        };

        let (replies, _, unanswered) = ask(MountAnswers::default());
        assert_eq!(replies, [gio::MountOperationResult::Aborted]);
        assert_eq!(
            unanswered,
            Some(UnansweredPrompt::Question(MountQuestion {
                message: question.to_owned(),
                choices: vec!["Log In Anyway".to_owned(), "Cancel Login".to_owned()],
            }))
        );

        let (replies, choice, unanswered) = ask(MountAnswers {
            login: None,
            question: Some(QuestionAnswer {
                question: question.to_owned(),
                choice: 0,
            }),
        });
        assert_eq!(replies, [gio::MountOperationResult::Handled]);
        assert_eq!(choice, 0);
        assert_eq!(unanswered, None);

        // 换了问题就不拿旧的回答去答。
        let (replies, _, _) = ask(MountAnswers {
            login: None,
            question: Some(QuestionAnswer {
                question: "Another question".to_owned(),
                choice: 0,
            }),
        });
        assert_eq!(replies, [gio::MountOperationResult::Aborted]);
    })
    .await
    .unwrap();
}

/// 同一个错误码配英文、中文两种消息，分类必须相同：分类只看错误码。
fn in_both_languages(code: gio::IOErrorEnum, english: &str, chinese: &str) -> [glib::Error; 2] {
    [
        glib::Error::new(code, english),
        glib::Error::new(code, chinese),
    ]
}

#[test]
fn missing_backends_are_classified_by_error_code_in_any_language() {
    let smb = connection(NetworkProtocol::Smb, "smb://server/photos").location();
    let classify = |error| classify_mount_error(&smb.uri, smb.protocol.backend_name(), error, None);
    for code in [
        gio::IOErrorEnum::NotSupported,
        gio::IOErrorEnum::NotMountableFile,
        gio::IOErrorEnum::NotMounted,
    ] {
        for error in in_both_languages(code, "Location is not mountable", "位置不可挂载") {
            assert!(matches!(
                classify(error),
                NetworkMountError::BackendUnavailable {
                    backend: "gvfs-smb",
                    ..
                }
            ));
        }
    }
    let other = glib::Error::new(gio::IOErrorEnum::Failed, "Location is not mountable");
    assert!(matches!(
        classify(other),
        NetworkMountError::MountFailed { .. }
    ));
}

#[test]
fn rejected_sign_ins_are_classified_by_error_code_in_any_language() {
    let dav = connection(NetworkProtocol::WebDav, "davs://example.test/docs").location();
    for error in in_both_languages(
        gio::IOErrorEnum::PermissionDenied,
        "Permission denied",
        "权限不够",
    ) {
        assert!(matches!(
            classify_mount_error(&dav.uri, dav.protocol.backend_name(), error, None),
            NetworkMountError::AuthenticationFailed { .. }
        ));
    }
    for error in in_both_languages(
        gio::IOErrorEnum::FailedHandled,
        "Password dialog cancelled",
        "密码对话框已取消",
    ) {
        let prompt = LoginPrompt {
            message: String::new(),
            default_user: String::new(),
            default_domain: String::new(),
            needs_username: true,
            needs_domain: false,
            anonymous_supported: false,
            saving_supported: true,
            rejected: false,
        };
        assert!(matches!(
            classify_mount_error(
                &dav.uri,
                dav.protocol.backend_name(),
                error,
                Some(UnansweredPrompt::Login(prompt.clone()))
            ),
            NetworkMountError::LoginRequired { prompt: asked, .. } if asked == prompt
        ));
    }
}

#[test]
fn declined_questions_and_other_failures_keep_their_own_kind() {
    let sftp = connection(NetworkProtocol::Sftp, "sftp://ym@server/srv").location();
    // 放弃提问以后各后端报的错误码不一样。
    for code in [
        gio::IOErrorEnum::FailedHandled,
        gio::IOErrorEnum::Failed,
        gio::IOErrorEnum::PermissionDenied,
    ] {
        let asked = classify_mount_error(
            &sftp.uri,
            sftp.protocol.backend_name(),
            glib::Error::new(code, "Login dialog cancelled"),
            Some(UnansweredPrompt::Question(MountQuestion {
                message: "Unknown host key".to_owned(),
                choices: vec!["Log In Anyway".to_owned()],
            })),
        );
        assert!(matches!(
            asked,
            NetworkMountError::QuestionAsked { question, .. } if question.message == "Unknown host key"
        ));
    }
    for error in in_both_languages(
        gio::IOErrorEnum::HostNotFound,
        "Host not found",
        "找不到主机",
    ) {
        assert!(matches!(
            classify_mount_error(&sftp.uri, sftp.protocol.backend_name(), error, None),
            NetworkMountError::MountFailed { uri, .. } if uri == "sftp://ym@server/srv"
        ));
    }
}

#[test]
fn an_existing_mount_counts_as_mounted_in_any_language() {
    for error in in_both_languages(
        gio::IOErrorEnum::AlreadyMounted,
        "Location is already mounted",
        "位置已经挂载",
    ) {
        assert!(already_mounted_is_success(error).is_ok());
    }
    assert!(already_mounted_is_success(glib::Error::new(gio::IOErrorEnum::Failed, "x")).is_err());
}

#[test]
fn the_mounted_location_gives_its_local_path_directly() {
    let directory = tempdir().unwrap();
    let local = NetworkLocation {
        protocol: NetworkProtocol::Smb,
        uri: gio::File::for_path(directory.path()).uri().to_string(),
    };
    assert_eq!(local.local_path().unwrap(), directory.path());

    let not_mounted =
        connection(NetworkProtocol::Smb, "smb://server.invalid/not-mounted").location();
    assert!(matches!(
        not_mounted.local_path(),
        Err(NetworkMountError::MountPathUnavailable { .. })
    ));
}

#[test]
fn typed_addresses_are_recognised_by_their_scheme() {
    let cases = [
        ("smb://nas/photos", NetworkProtocol::Smb, "smb://nas/photos"),
        (
            "https://cloud.example/remote.php/dav",
            NetworkProtocol::WebDav,
            "davs://cloud.example/remote.php/dav",
        ),
        (
            "sftp://ym@box/home/ym",
            NetworkProtocol::Sftp,
            "sftp://ym@box/home/ym",
        ),
        (
            "ftp://files.example/pub/",
            NetworkProtocol::Ftp,
            "ftp://files.example/pub",
        ),
        (
            "ftps://files.example",
            NetworkProtocol::Ftp,
            "ftps://files.example",
        ),
        (
            " nfs://nas/export ",
            NetworkProtocol::Nfs,
            "nfs://nas/export",
        ),
    ];
    for (typed, protocol, uri) in cases {
        assert_eq!(
            NetworkLocation::parse(typed).unwrap(),
            NetworkLocation {
                protocol,
                uri: uri.to_owned()
            },
            "{typed}"
        );
    }
    for rejected in [
        "mtp://phone/",
        "sftp://ym:secret@box/",
        "/home/ym",
        "smb://nas",
    ] {
        assert!(NetworkLocation::parse(rejected).is_err(), "{rejected}");
    }
}

#[test]
fn locations_connected_outside_the_saved_list_are_listed_as_unsaved() {
    let mounted = |uri: &str| MountedNetworkLocation {
        location: NetworkLocation::parse(uri).unwrap(),
        label: uri.to_owned(),
        path: PathBuf::from("/run/user/1000/gvfs/x"),
    };
    let saved = [
        connection(NetworkProtocol::Smb, "smb://nas/photos"),
        connection(NetworkProtocol::Sftp, "sftp://ym@box/srv"),
        connection(NetworkProtocol::WebDav, "davs://cloud/remote.php/dav"),
    ];
    let unsaved = unsaved_locations(
        vec![
            mounted("smb://nas/photos/"),
            mounted("sftp://ym@box/"),
            // WebDAV 的挂载根在上面几层。
            mounted("davs://cloud/"),
            mounted("smb://nas/movies/"),
            mounted("ftp://files/"),
        ],
        &saved,
    );

    assert_eq!(
        unsaved
            .iter()
            .map(|mounted| mounted.location.uri.as_str())
            .collect::<Vec<_>>(),
        ["smb://nas/movies", "ftp://files"]
    );
}
