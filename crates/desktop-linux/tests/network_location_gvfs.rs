//! 真 GVfs 上按地址挂载：只在测试虚拟机里手动跑，默认跳过。
//!
//! ```sh
//! DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus \
//!   BENNU_SFTP_TEST_URI=sftp://arch@localhost/home/arch BENNU_SFTP_TEST_PASSWORD=arch \
//!   ./network_location_gvfs --ignored --nocapture
//! ```

use desktop_linux::{
    load_mounted_network_locations, mount_network_location, unmount_network_location, MountAnswers,
    MountLogin, NetworkLocation, NetworkMountError, PassphraseRetention, QuestionAnswer,
};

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
