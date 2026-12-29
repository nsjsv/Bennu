//! 真 GVfs 上按地址挂载：只在测试虚拟机里手动跑，默认跳过。
//!
//! ```sh
//! DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus \
//!   BENNU_SFTP_TEST_URI=sftp://arch@localhost/home/arch BENNU_SFTP_TEST_PASSWORD=arch \
//!   ./network_location_gvfs --ignored --nocapture
//! ```
//!
//! 局域网那条要一台 Samba 服务器和它上面一个游客能进的共享：
//! `BENNU_SMB_TEST_SERVER=smb://bennu-vm.local BENNU_SMB_TEST_SHARE=photos`。

use desktop_linux::{
    list_network_neighborhood, load_mounted_network_locations, mount_network_location,
    network_neighborhood_listings, unmount_network_location, MountAnswers, MountLogin,
    NetworkLocation, NetworkMountError, NetworkNeighborhood, NetworkTarget, PassphraseRetention,
    QuestionAnswer,
};
use futures_util::StreamExt;

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

fn user(password: &str) -> MountLogin {
    MountLogin::User {
        username: None,
        domain: None,
        password: password.to_owned(),
        retention: PassphraseRetention::Forget,
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs GVfs and an SSH server in the test VM, see the module docs"]
async fn sftp_asks_its_questions_through_the_user_and_then_mounts() {
    let location = NetworkLocation::parse(&env("BENNU_SFTP_TEST_URI")).unwrap();
    let password = env("BENNU_SFTP_TEST_PASSWORD");
    let mut answers = MountAnswers::default();
    let mut wrong_password_tried = false;
    for _ in 0..6 {
        match mount_network_location(location.clone(), answers.clone()).await {
            Ok(path) => {
                println!("mounted at {}", path.display());
                assert!(path.is_dir());
                assert!(
                    load_mounted_network_locations()
                        .await
                        .unwrap()
                        .iter()
                        .any(|mounted| mounted.path == path || path.starts_with(&mounted.path)),
                    "listed among mounted locations"
                );
                unmount_network_location(location).await.expect("unmount");
                assert!(wrong_password_tried, "a wrong password was tried first");
                return;
            }
            Err(NetworkMountError::QuestionAsked { question, .. }) => {
                println!("question: {} {:?}", question.message, question.choices);
                answers.question = Some(QuestionAnswer {
                    question: question.message,
                    choice: 0,
                });
            }
            Err(NetworkMountError::LoginRequired { prompt, .. }) => {
                println!("login: {prompt:?}");
                if !wrong_password_tried {
                    wrong_password_tried = true;
                    answers.login = Some(user("definitely-wrong"));
                } else {
                    assert!(
                        prompt.rejected,
                        "the wrong password is reported as rejected"
                    );
                    answers.login = Some(user(&password));
                }
            }
            Err(other) => panic!("{other}"),
        }
    }
    panic!("did not mount after answering");
}

/// 服务器没开、名字找不到，和密码被拒是两回事：存着的密码靠这个留得住。只要有 GVfs 就能跑。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs GVfs, see the module docs"]
async fn a_server_that_is_off_does_not_refuse_the_password() {
    for address in [
        "ftp://me@127.0.0.1:1/",
        "ftp://me@nas.invalid/",
        "sftp://me@127.0.0.1:1/",
        "sftp://me@nas.invalid/",
        "smb://me@127.0.0.1:1/share",
        "davs://me@127.0.0.1:1/",
    ] {
        let answers = MountAnswers {
            login: Some(user("right")),
            question: None,
        };
        let location = NetworkLocation::parse(address).unwrap();
        let error = mount_network_location(location, answers).await.unwrap_err();
        println!("{address}: {error:?}");
        assert!(matches!(
            error,
            NetworkMountError::MountFailed { .. } | NetworkMountError::BackendUnavailable { .. }
        ));
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs GVfs and a Samba server in the test VM, see the module docs"]
async fn a_computer_lists_its_shares_and_a_guest_share_opens() {
    let whole = Box::pin(network_neighborhood_listings(
        NetworkNeighborhood::whole_network(),
    ))
    .next()
    .await
    .expect("a first listing");
    println!("whole network: {whole:?}");
    assert!(whole.is_ok());

    let server = NetworkNeighborhood::parse(&env("BENNU_SMB_TEST_SERVER")).unwrap();
    let shares = list_network_neighborhood(server)
        .await
        .expect("list shares");
    println!("shares: {shares:?}");
    let share_name = env("BENNU_SMB_TEST_SHARE");
    let share = shares
        .iter()
        .find(|share| share.name == share_name)
        .expect("the share is listed");
    let NetworkTarget::Location(location) = &share.target else {
        panic!("a share opens as a location: {share:?}");
    };
    let mut answers = MountAnswers::default();
    for _ in 0..2 {
        match mount_network_location(location.clone(), answers.clone()).await {
            Ok(path) => {
                println!("mounted at {}", path.display());
                assert!(path.is_dir());
                unmount_network_location(location.clone())
                    .await
                    .expect("unmount");
                return;
            }
            Err(NetworkMountError::LoginRequired { prompt, .. }) => {
                assert!(prompt.anonymous_supported, "{prompt:?}");
                answers.login = Some(MountLogin::Anonymous);
            }
            Err(other) => panic!("{other}"),
        }
    }
    panic!("the guest share did not mount");
}
