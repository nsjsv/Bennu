//! 打开的程序进自己的 systemd 分组：私有的 dbus-daemon 上放一个假的 systemd，看它收到的请求，不碰用户的会话。
//! GIO 第一次用时就记下总线和 XDG 目录，所以单独一个文件，只有一个测试。

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use desktop_linux::{open_paths_with, ApplicationLaunch, TerminalChoice};
use tokio::sync::mpsc;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

struct PrivateBus {
    daemon: Child,
    address: String,
}

impl PrivateBus {
    fn start() -> Self {
        let mut daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("start a private dbus-daemon");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("piped stdout"))
            .read_line(&mut address)
            .expect("read the bus address");
        Self {
            daemon,
            address: address.trim().to_owned(),
        }
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        self.daemon.kill().expect("stop the private dbus-daemon");
        self.daemon.wait().expect("reap the private dbus-daemon");
    }
}

type Properties = Vec<(String, OwnedValue)>;

/// 收到的一次请求。
struct AskedScope {
    name: String,
    slice: String,
    pids: Vec<u32>,
    /// 那时进程都还没换成要跑的程序。
    waiting: bool,
}

struct FakeSystemd {
    scopes: mpsc::UnboundedSender<AskedScope>,
}

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl FakeSystemd {
    async fn start_transient_unit(
        &self,
        name: String,
        _mode: String,
        properties: Properties,
        _other_units: Vec<(String, Properties)>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> OwnedObjectPath {
        let mut properties: HashMap<_, _> = properties.into_iter().collect();
        let mut property = |name: &str| properties.remove(name).expect("a property");
        let pids = Vec::<u32>::try_from(property("PIDs")).expect("a list of PIDs");
        let program_of = |pid: &u32| fs::read_link(format!("/proc/{pid}/exe")).ok();
        let ours = std::env::current_exe().ok();
        let scope = AskedScope {
            name: name.clone(),
            slice: String::try_from(property("Slice")).expect("a slice"),
            waiting: pids.iter().all(|pid| program_of(pid) == ours),
            pids,
        };
        self.scopes.send(scope).expect("the test is listening");
        let job = OwnedObjectPath::try_from("/org/freedesktop/systemd1/job/1").expect("a path");
        Self::job_removed(&emitter, 1, job.clone(), &name, "done")
            .await
            .expect("tell that the job is done");
        job
    }

    #[zbus(signal)]
    async fn job_removed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        job: OwnedObjectPath,
        unit: &str,
        outcome: &str,
    ) -> zbus::Result<()>;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_process_we_open_gets_a_scope_named_after_its_program() {
    let bus = PrivateBus::start();
    let directory = tempfile::tempdir().expect("temp dir");
    let root = directory.path();
    let applications = root.join("applications");
    let records = root.join("records");
    fs::create_dir(&applications).expect("create applications directory");
    fs::create_dir(&records).expect("create records directory");
    let viewer = root.join("viewer");
    let script = format!("#!/bin/sh\n: > '{}'/$$\n", records.display());
    fs::write(&viewer, script).expect("write fake program");
    fs::set_permissions(&viewer, fs::Permissions::from_mode(0o755)).expect("make it executable");
    // 一次只收一个文件：两个文件起两个进程。
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Viewer\nExec={} %f\n",
        viewer.display()
    );
    fs::write(applications.join("org.bennu.test-viewer.desktop"), entry).expect("write entry");
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &bus.address);
    std::env::set_var("XDG_DATA_HOME", root);
    std::env::set_var("XDG_CONFIG_HOME", root.join("config"));

    let (scopes, mut asked) = mpsc::unbounded_channel();
    let _systemd = zbus::connection::Builder::session()
        .and_then(|builder| builder.name("org.freedesktop.systemd1"))
        .and_then(|builder| builder.serve_at("/org/freedesktop/systemd1", FakeSystemd { scopes }))
        .expect("describe the fake systemd")
        .build()
        .await
        .expect("put the fake systemd on the bus");

    open_paths_with(
        vec![root.join("one.txt"), root.join("two.txt")],
        ApplicationLaunch::Installed("org.bennu.test-viewer.desktop".to_owned()),
        None,
        &TerminalChoice::Automatic,
    )
    .await
    .expect("open both files");

    let mut moved = BTreeSet::new();
    for _ in 0..2 {
        let scope = asked.try_recv().expect("asked before it says it opened");
        let name = &scope.name;
        assert!(name.starts_with("app-org.bennu.test\\x2dviewer-"), "{name}");
        assert!(name.ends_with(".scope"), "{name}");
        assert_eq!(scope.slice, "app.slice");
        assert_eq!(scope.pids.len(), 1, "一个进程一组");
        assert!(scope.waiting, "建好组之前程序还没跑起来");
        moved.extend(scope.pids);
    }
    let started = || -> BTreeSet<u32> {
        let names = fs::read_dir(&records).expect("read records");
        names
            .map(|entry| entry.expect("read a record").file_name())
            .map(|pid| pid.to_str().expect("a PID").parse().expect("a PID"))
            .collect()
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while started().len() < 2 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(moved, started());
}
