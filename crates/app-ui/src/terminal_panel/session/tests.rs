use std::os::unix::ffi::OsStringExt;
use std::time::Duration;

use super::*;

type Events = tokio::sync::mpsc::UnboundedReceiver<(SessionId, SessionEvent)>;

fn spawn(program: &str, arguments: &[&str], folder: &Path) -> (TerminalSession, Events) {
    let (sender, events) = tokio::sync::mpsc::unbounded_channel();
    let session = spawn_terminal_session(
        1,
        &CommandInvocation {
            program: program.into(),
            arguments: arguments.iter().map(Into::into).collect(),
            working_directory: folder.to_path_buf(),
        },
        TerminalDimensions {
            columns: 80,
            screen_lines: 24,
        },
        &sender,
    )
    .expect("spawn");
    (session, events)
}

/// 等到 `wanted` 认出一个事件为止，返回它；中间的跳过。
fn wait_for<T>(events: &mut Events, wanted: impl Fn(&SessionEvent) -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        match events.try_recv() {
            Ok((_, event)) => {
                if let Some(found) = wanted(&event) {
                    return found;
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    panic!("the terminal session never reported what the test waits for");
}

fn ended(events: &mut Events) -> Result<ExitStatus, String> {
    wait_for(events, |event| match event {
        SessionEvent::Ended(end) => Some(end.clone()),
        _ => None,
    })
}

#[test]
fn output_is_parsed_into_the_screen_off_the_ui_thread() {
    let folder = tempfile::tempdir().unwrap();
    let (session, mut events) = spawn("/bin/sh", &["-c", "printf hello; read x"], folder.path());

    wait_for_line(&session, &mut events, "hello");
    session.write_input(b"\r");
    assert!(ended(&mut events).unwrap().success());
}

#[test]
fn an_unfinished_synchronized_update_is_shown_after_its_timeout() {
    let folder = tempfile::tempdir().unwrap();
    // 开了同步更新（DECSET 2026）不收尾、也不再输出：读线程得自己按时醒来把攒着的画出来。
    let (session, mut events) = spawn(
        "/bin/sh",
        &["-c", "printf '\\033[?2026hheld'; read x"],
        folder.path(),
    );

    wait_for_line(&session, &mut events, "held");
    session.write_input(b"\r");
    assert!(ended(&mut events).unwrap().success());
}

#[test]
fn erasing_in_line_input_removes_a_whole_character() {
    let folder = tempfile::tempdir().unwrap();
    let (session, mut events) = spawn(
        "/bin/sh",
        &["-c", "read -r line; printf %s \"$line\" > got"],
        folder.path(),
    );

    // 退格（^?）删掉三个字节的「中」，不留半个字。
    session.write_input("中\x7f文\r".as_bytes());
    assert!(ended(&mut events).unwrap().success());
    assert_eq!(
        std::fs::read(folder.path().join("got")).unwrap(),
        "文".as_bytes()
    );
}

#[test]
fn programs_started_later_do_not_get_the_terminal() {
    let folder = tempfile::tempdir().unwrap();
    let (session, mut events) = spawn("/bin/sh", &["-c", "printf x; read x"], folder.path());
    wait_for_line(&session, &mut events, "x");

    let listed = std::process::Command::new("ls")
        .args(["-l", "/proc/self/fd"])
        .output()
        .unwrap();
    assert!(
        !String::from_utf8_lossy(&listed.stdout).contains("ptmx"),
        "{}",
        String::from_utf8_lossy(&listed.stdout)
    );
    session.write_input(b"\r");
    ended(&mut events).unwrap();
}

#[test]
fn the_end_brings_the_exit_status() {
    let folder = tempfile::tempdir().unwrap();
    let (_session, mut events) = spawn("/bin/sh", &["-c", "exit 3"], folder.path());

    assert_eq!(ended(&mut events).unwrap().exit_code(), 3);
}

/// 等到屏幕最后一行是 `line`。
fn wait_for_line(session: &TerminalSession, events: &mut Events, line: &str) {
    wait_for(events, |event| {
        (matches!(event, SessionEvent::Wakeup) && session.emulator.last_lines(1) == line)
            .then_some(())
    });
}

#[test]
fn a_directory_change_of_the_waiting_shell_is_seen_once() {
    let folder = tempfile::tempdir().unwrap();
    let inner = folder.path().canonicalize().unwrap().join("inner");
    std::fs::create_dir(&inner).unwrap();
    let (mut session, mut events) = spawn(
        "/bin/sh",
        &["-c", "cd inner && printf x && read x"],
        folder.path(),
    );

    wait_for_line(&session, &mut events, "x");
    assert_eq!(session.directory_change(), Some(inner));
    assert_eq!(session.directory_change(), None);
    session.write_input(b"\r");
    ended(&mut events).unwrap();
}

#[test]
fn the_directory_of_a_shell_running_a_foreground_job_is_not_looked_at() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("inner")).unwrap();
    // `set -m`：前台作业有自己的进程组，跟交互 shell 一样。
    let (mut session, mut events) = spawn(
        "/bin/sh",
        &["-c", "set -m; cd inner && printf x && sleep 30"],
        folder.path(),
    );

    wait_for_line(&session, &mut events, "x");
    let deadline = Instant::now() + Duration::from_secs(20);
    while session.shell_in_foreground().is_some() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(session.directory_change(), None);
}

#[test]
fn arguments_reach_the_program_byte_for_byte() {
    let folder = tempfile::tempdir().unwrap();
    let name = std::ffi::OsString::from_vec(vec![0xb2, 0xe2, b'.', b't', b'x', b't']);
    let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
    let _session = spawn_terminal_session(
        1,
        &CommandInvocation {
            program: "/bin/sh".into(),
            arguments: vec![
                "-c".into(),
                "printf %s \"$1\" > given".into(),
                "bennu".into(),
                name.clone(),
            ],
            working_directory: folder.path().to_path_buf(),
        },
        TerminalDimensions {
            columns: 80,
            screen_lines: 24,
        },
        &sender,
    )
    .expect("spawn");

    assert!(ended(&mut events).unwrap().success());
    assert_eq!(
        std::fs::read(folder.path().join("given")).unwrap(),
        name.into_vec()
    );
}

#[test]
fn a_shell_running_a_foreground_job_is_not_idle() {
    let folder = tempfile::tempdir().unwrap();
    // 什么都没打出来的 shell（还在读 rc）不算在等输入。用一个从不打字的，不跟它起得多快赛跑。
    let (silent, _silent_events) = spawn("/bin/sh", &["-c", "read x"], folder.path());
    let (waiting, _events) = spawn("/bin/sh", &["-c", "printf '$ '; read x"], folder.path());
    // `set -m`：作业控制打开，前台作业有自己的进程组，跟交互 shell 一样。
    let (busy, _busy_events) = spawn(
        "/bin/sh",
        &["-c", "set -m; printf '$ '; sleep 30"],
        folder.path(),
    );

    let deadline = Instant::now() + Duration::from_secs(20);
    while !waiting.shell_is_idle() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(waiting.shell_is_idle());
    assert!(!busy.shell_is_idle());
    assert!(!silent.shell_is_idle());
}

/// 写端已断（如 shell 那头关了伪终端）：每次写都失败，并记下被调用了几次。
struct BrokenPty(Arc<std::sync::atomic::AtomicUsize>);

impl Write for BrokenPty {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(std::io::Error::from_raw_os_error(libc::EIO))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_failed_write_disconnects_the_session_and_drops_later_input() {
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let input = PtyInput::spawn(
        1,
        Box::new(BrokenPty(Arc::clone(&attempts))),
        Arc::new(OnceLock::new()),
    )
    .unwrap();

    input.write(b"ls\r");
    let deadline = Instant::now() + Duration::from_secs(10);
    while input.failure.get().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    input.write(b"pwd\r");
    std::thread::sleep(Duration::from_millis(50));

    assert!(input.failure.get().is_some());
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn scanned_shells_are_deduplicated_and_interactive_only() {
    let shells = scan_interactive_shells();
    assert!(shells.iter().any(|shell| shell.ends_with("/bash")));

    let mut basenames: Vec<&str> = shells
        .iter()
        .map(|shell| {
            Path::new(shell)
                .file_name()
                .and_then(|name| name.to_str())
                .expect("shell path has a file name")
        })
        .collect();
    basenames.sort_unstable();
    let duplicate_count = basenames.len()
        - basenames
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>()
            .len();
    assert_eq!(duplicate_count, 0, "duplicate shell entries: {basenames:?}");

    for basename in &basenames {
        assert!(
            INTERACTIVE_SHELL_NAMES.contains(basename),
            "non-interactive shell leaked into the list: {basename}"
        );
    }
}
