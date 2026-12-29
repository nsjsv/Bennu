//! 打开的程序拿得到窗口管理器给的激活令牌：命令行的从环境变量里，经 D-Bus 起的从消息里。GIO 第一次用时就记下总线和
//! XDG 目录，所以单独一个文件，只有一个测试。

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use desktop_linux::{open_paths_with, ApplicationLaunch, LaunchContext, TerminalChoice};
use tokio::sync::mpsc;
use zbus::zvariant::OwnedValue;

mod private_bus;
use private_bus::PrivateBus;

struct FakeEditor {
    opened: mpsc::UnboundedSender<HashMap<String, OwnedValue>>,
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl FakeEditor {
    async fn open(&self, _uris: Vec<String>, platform_data: HashMap<String, OwnedValue>) {
        self.opened
            .send(platform_data)
            .expect("the test is listening");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_program_we_open_gets_the_activation_token() {
    let bus = PrivateBus::start();
    let directory = tempfile::tempdir().expect("temp dir");
    let root = directory.path();
    let applications = root.join("applications");
    fs::create_dir(&applications).expect("create applications directory");
    let viewer = root.join("viewer");
    let seen = root.join("seen");
    let script = format!(
        "#!/bin/sh\necho \"$XDG_ACTIVATION_TOKEN $DESKTOP_STARTUP_ID\" > '{0}.part'\nmv '{0}.part' '{0}'\n",
        seen.display()
    );
    fs::write(&viewer, script).expect("write fake program");
    fs::set_permissions(&viewer, fs::Permissions::from_mode(0o755)).expect("make it executable");
    let viewer = viewer.display();
    for (id, keys) in [
        ("org.bennu.TestViewer", ""),
        (
            "org.bennu.TestEditor",
            "DBusActivatable=true\nStartupNotify=true\n",
        ),
    ] {
        let entry =
            format!("[Desktop Entry]\nType=Application\nName={id}\nExec={viewer} %U\n{keys}");
        fs::write(applications.join(format!("{id}.desktop")), entry).expect("write entry");
    }
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.address);
    std::env::set_var("XDG_DATA_HOME", root);
    std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
    let (opened, mut openings) = mpsc::unbounded_channel();
    let _editor = zbus::connection::Builder::session()
        .and_then(|builder| builder.name("org.bennu.TestEditor"))
        .and_then(|builder| builder.serve_at("/org/bennu/TestEditor", FakeEditor { opened }))
        .expect("describe the fake editor")
        .build()
        .await
        .expect("put the fake editor on the bus");
    let open_with = async |id: &str| {
        open_paths_with(
            vec![root.join("notes.txt")],
            ApplicationLaunch::Installed(format!("{id}.desktop")),
            None,
            &LaunchContext {
                terminal: TerminalChoice::Automatic,
                activation_token: Some("token-1".to_owned()),
            },
        )
        .await
        .expect("open the file");
    };

    open_with("org.bennu.TestEditor").await;
    let platform_data = tokio::time::timeout(Duration::from_secs(10), openings.recv())
        .await
        .expect("asked in time")
        .expect("still on the bus");
    let token = platform_data.get("activation-token").expect("a token");
    assert_eq!(<&str>::try_from(token), Ok("token-1"));

    open_with("org.bennu.TestViewer").await;
    let started = std::time::Instant::now();
    while !seen.exists() {
        assert!(started.elapsed() < Duration::from_secs(10), "it ran");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let seen = fs::read_to_string(&seen).expect("read what it saw");
    assert_eq!(seen, "token-1 token-1\n");
}
