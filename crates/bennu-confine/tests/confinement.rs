//! 替身工具 `bennu-confine-probe` 在 `bennu-confine` 的限制下试着越界。文件、抽象 socket、信号的限制
//! 要内核有 landlock（5.13 起；抽象 socket、信号 6.12 起）：这些测试在没有的内核上会失败，不跳过。

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output};

const LAUNCHER: &str = env!("CARGO_BIN_EXE_bennu-confine");
const PROBE: &str = env!("CARGO_BIN_EXE_bennu-confine-probe");

fn confined(flags: &[&str], probe: &[&str]) -> Output {
    Command::new(LAUNCHER)
        .args(flags)
        .arg("--")
        .arg(PROBE)
        .args(probe)
        .output()
        .unwrap()
}

#[track_caller]
fn assert_denied(output: &Output) {
    assert_eq!(
        output.status.code(),
        Some(1),
        "expected denied, got {:?}: {}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[track_caller]
fn assert_allowed(output: &Output) {
    assert!(
        output.status.success(),
        "expected allowed, got {:?}: {}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn the_tool_gets_its_arguments_and_output_passes_through() {
    let output = Command::new(LAUNCHER)
        .args(["--", "/bin/echo", "--read", "ok"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"--read ok\n");
}

#[test]
fn only_file_tools_have_zero_core_limits() {
    use rustix::process::{getrlimit, Resource};
    use tool_confinement::{file_operation_command, std_command, ToolAccess};

    let before = getrlimit(Resource::Core);
    for mut command in [
        std_command("cat", &ToolAccess::system_only()),
        file_operation_command("cat").into_std(),
    ] {
        let output = command.arg("/proc/self/limits").output().unwrap();
        assert_allowed(&output);
        let reported = String::from_utf8(output.stdout).unwrap();
        let core = reported
            .lines()
            .find_map(|line| line.strip_prefix("Max core file size"))
            .unwrap();
        assert!(core.split_whitespace().eq(["0", "0", "bytes"]), "{core}");
    }
    assert_eq!(getrlimit(Resource::Core), before);
}

#[test]
fn a_tool_that_cannot_start_exits_127() {
    let output = Command::new(LAUNCHER)
        .args(["--", "/nonexistent/tool"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(127));
}

#[test]
fn the_network_is_unreachable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    assert_denied(&confined(&[], &["tcp", &port]));
    assert_denied(&confined(&[], &["udp"]));
    // 要本机 unix socket 的（LibreOffice）也只给 unix。
    assert_denied(&confined(&["--unix-sockets"], &["tcp", &port]));
}

#[test]
fn unix_sockets_are_refused_unless_asked_for() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("bus");
    let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    assert_denied(&confined(&[], &["unix", path.to_str().unwrap()]));
    // 用显卡的能开监听的（CUDA 要），还是连不上别人。
    let write = ["--gpu", "--write", directory.path().to_str().unwrap()];
    let listening = directory.path().join("listening");
    assert_allowed(&confined(&write, &["pipe", listening.to_str().unwrap()]));
    assert_denied(&confined(&write, &["unix", path.to_str().unwrap()]));
}

#[test]
fn other_processes_cannot_be_traced() {
    let mut sleeper = Command::new("sleep").arg("30").spawn().unwrap();
    let outcome = confined(&[], &["ptrace", &sleeper.id().to_string()]);
    sleeper.kill().unwrap();
    sleeper.wait().unwrap();
    assert_denied(&outcome);
}

#[test]
fn kernel_interfaces_that_widen_the_reach_are_refused() {
    for probe in ["io-uring", "keyring", "user-namespace"] {
        assert_denied(&confined(&[], &[probe]));
    }
}

/// 主程序里没设 CLOEXEC 的 fd 不漏给工具。
#[test]
fn inherited_descriptors_do_not_reach_the_tool() {
    let mut fds = [0; 2];
    // SAFETY: 两个 fd 归这个测试，最后关掉。不设 CLOEXEC：模拟主程序里漏设的。
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    let outcome = confined(&[], &["inherited-fd", &fds[0].to_string()]);
    // SAFETY: 上面建的。
    unsafe {
        libc::close(fds[0]);
        libc::close(fds[1]);
    }
    assert_denied(&outcome);
}

#[test]
fn only_the_given_file_and_system_files_are_readable() {
    let home = tempfile::tempdir().unwrap();
    let ssh = home.path().join(".ssh");
    std::fs::create_dir(&ssh).unwrap();
    let secret = ssh.join("id_ed25519");
    std::fs::write(&secret, "secret").unwrap();
    let input = home.path().join("video.mp4");
    std::fs::write(&input, "video").unwrap();
    let read = |path: &Path| {
        Command::new(LAUNCHER)
            .env("HOME", home.path())
            .args(["--read", input.to_str().unwrap(), "--", PROBE, "read"])
            .arg(path)
            .output()
            .unwrap()
    };
    assert_allowed(&read(&input));
    assert_allowed(&read(Path::new("/etc/os-release")));
    assert_denied(&read(&secret));
    // 别的进程的环境变量（里面常有令牌）也读不到。
    assert_denied(&read(
        &Path::new("/proc")
            .join(std::process::id().to_string())
            .join("environ"),
    ));
}

#[test]
fn only_the_given_directory_is_writable() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("output");
    std::fs::create_dir(&output).unwrap();
    let flags = ["--write", output.to_str().unwrap()];
    assert_allowed(&confined(
        &flags,
        &["write", output.join("page.png").to_str().unwrap()],
    ));
    assert_denied(&confined(
        &flags,
        &["write", directory.path().join("outside").to_str().unwrap()],
    ));
}

#[test]
fn a_folder_given_for_listing_keeps_its_files_closed() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("notes.txt");
    std::fs::write(&file, "secret").unwrap();
    let folder = folder.path().to_str().unwrap();
    assert_denied(&confined(&[], &["list", folder]));
    assert_allowed(&confined(&["--list", folder], &["list", folder]));
    for attempt in ["read", "write"] {
        assert_denied(&confined(
            &["--list", folder],
            &[attempt, file.to_str().unwrap()],
        ));
    }
}

#[test]
fn the_session_and_other_processes_are_out_of_reach() {
    // 抽象 socket（不少桌面服务用它）：给了 unix socket 也连不上域外的。
    use std::os::linux::net::SocketAddrExt;
    let name = format!("bennu-confine-test-{}", std::process::id());
    let address = std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes()).unwrap();
    let _listener = std::os::unix::net::UnixListener::bind_addr(&address).unwrap();
    assert_denied(&confined(&["--unix-sockets"], &["abstract", &name]));
    // 给域外进程（这里是测试进程自己）发信号。
    assert_denied(&confined(&[], &["signal", &std::process::id().to_string()]));
}

/// 读 stdin 的工具照样拿得到主程序给的管道（stdin、stdout、stderr 不受 CLOEXEC 影响）。
#[test]
fn standard_streams_are_kept() {
    let mut child = Command::new(LAUNCHER)
        .args(["--", "/bin/cat"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(b"piped").unwrap();
    let mut echoed = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut echoed)
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(echoed, "piped");
}

/// 私有 /tmp（LibreOffice 用）：真正的 /tmp 看不到；往 /tmp 写的落在它自己的内存盘里；交给它的工作区照样
/// 写得进真的；交给它读的文档（本来就在 /tmp 下）读得到、改不了。
#[test]
fn a_private_tmp_hides_the_real_one_and_keeps_the_given_paths() {
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret");
    std::fs::write(&secret, "secret").unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let document_directory = tempfile::tempdir().unwrap();
    let document = document_directory.path().join("report.docx");
    std::fs::write(&document, "document").unwrap();
    assert!(outside.path().starts_with("/tmp") && workspace.path().starts_with("/tmp"));
    let flags = [
        "--private-dirs",
        "--read",
        document.to_str().unwrap(),
        "--write",
        workspace.path().to_str().unwrap(),
    ];

    assert_denied(&confined(&flags, &["read", secret.to_str().unwrap()]));
    let scratch = format!("/tmp/bennu-private-tmp-test-{}", std::process::id());
    assert_allowed(&confined(&flags, &["write", &scratch]));
    assert!(!Path::new(&scratch).exists(), "the scratch write must stay private");
    let output = workspace.path().join("output.pdf");
    assert_allowed(&confined(&flags, &["write", output.to_str().unwrap()]));
    assert!(output.exists(), "the workspace is the real one");
    assert_allowed(&confined(&flags, &["read", document.to_str().unwrap()]));
    assert_denied(&confined(&flags, &["write", document.to_str().unwrap()]));
}

/// 发行版的 /tmp、运行目录是带 nosuid、nodev（有的还有 noexec）的 tmpfs，这些标志进了工具的用户命名空间就被内核
/// 锁住。在这样的 /tmp 下私有 /tmp 照样建得起来（往 /tmp 写得进），交给它读的文档读得到、改不了。
#[test]
fn a_private_tmp_works_over_a_nosuid_nodev_noexec_tmp() {
    let under_locked_tmp = |probe: &[&str]| {
        Command::new("unshare")
            .args(["--user", "--map-root-user", "--mount", "sh", "-c"])
            .arg(
                "mount -t tmpfs -o nosuid,nodev,noexec tmpfs /tmp \
                 && echo document > /tmp/report.docx && exec \"$@\"",
            )
            .args([
                "sh",
                LAUNCHER,
                "--private-dirs",
                "--read",
                "/tmp/report.docx",
            ])
            .arg("--")
            .arg(PROBE)
            .args(probe)
            .output()
            .unwrap()
    };

    assert_allowed(&under_locked_tmp(&["write", "/tmp/scratch"]));
    assert_allowed(&under_locked_tmp(&["read", "/tmp/report.docx"]));
    assert_denied(&under_locked_tmp(&["write", "/tmp/report.docx"]));
}

/// 系统不让建用户命名空间时不起要私有 /tmp 的工具：退到真正的 /tmp 里，LibreOffice 要能删东西才转得成，等于能删
/// 用户自己放在 /tmp 下的文件（B-034，用户 2026-12-19 定不起）。
#[test]
fn without_user_namespaces_a_tool_that_needs_a_private_tmp_is_not_started() {
    let pipe = format!("/tmp/bennu-pipe-test-{}", std::process::id());

    let output = launched_refusing(libc::SYS_unshare)
        .args(["--unix-sockets", "--private-dirs", "--", PROBE, "pipe"])
        .arg(&pipe)
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(tool_confinement::exit::PRIVATE_DIRS_REFUSED)
    );
    assert!(!Path::new(&pipe).exists());
}

/// 有的系统让建用户命名空间、进去以后却不给权限（这里让改挂载传播时失败）。启动器在 fork 出的子进程里先试，
/// 当成不让建，自己没进建了一半的命名空间，也就不是安装出错（126）。
#[test]
fn a_namespace_refused_after_it_was_created_counts_as_refused() {
    let own_namespace = std::fs::read_link("/proc/self/ns/user").unwrap();
    let output = launched_refusing(libc::SYS_mount)
        .args(["--unix-sockets", "--private-dirs", "--", PROBE])
        .arg("user-namespace-is")
        .arg(&own_namespace)
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(tool_confinement::exit::PRIVATE_DIRS_REFUSED)
    );
}

/// 启动器在一个让 `syscall` 回 EPERM 的 seccomp 下起：模拟不让建用户命名空间的系统。
fn launched_refusing(syscall: libc::c_long) -> Command {
    let mut command = Command::new(LAUNCHER);
    // SAFETY: fork 出的子进程里只做两个系统调用，不分配内存。
    unsafe {
        command.pre_exec(move || {
            let statement = |code: u32, k: u32| libc::sock_filter {
                code: code as u16,
                jt: 0,
                jf: 0,
                k,
            };
            let mut filter = [
                statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
                libc::sock_filter {
                    code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
                    jt: 0,
                    jf: 1,
                    k: syscall as u32,
                },
                statement(
                    libc::BPF_RET | libc::BPF_K,
                    libc::SECCOMP_RET_ERRNO | libc::EPERM as u32,
                ),
                statement(libc::BPF_RET | libc::BPF_K, libc::SECCOMP_RET_ALLOW),
            ];
            let program = libc::sock_fprog {
                len: filter.len() as u16,
                filter: filter.as_mut_ptr(),
            };
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::syscall(
                    libc::SYS_seccomp,
                    libc::SECCOMP_SET_MODE_FILTER,
                    0,
                    &program,
                ) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command
}

/// 能建 unix socket 的工具（LibreOffice）连不上会话里的 socket（gpg-agent、ssh-agent、D-Bus 都在运行目录里）：
/// 内核的 landlock 管不了按路径连 socket，靠的是它看到的运行目录是空的。
#[test]
fn session_sockets_in_the_runtime_directory_are_out_of_reach() {
    let runtime = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let agent = runtime.path().join("gpg-agent");
    let _listener = std::os::unix::net::UnixListener::bind(&agent).unwrap();
    let output = Command::new(LAUNCHER)
        .env("XDG_RUNTIME_DIR", runtime.path())
        .args(["--unix-sockets", "--private-dirs", "--", PROBE, "unix"])
        .arg(&agent)
        .output()
        .unwrap();
    assert_denied(&output);
}
