//! 锁死后逐条做不该做的事（`--self-test`），断言每条都被挡住：要么返回错误码，要么进程被 SIGSYS 杀掉。

use std::os::fd::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, Output};

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Refused(i32),
    Killed,
    Allowed,
}

fn probe(name: &str) -> Outcome {
    let input = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(input.path(), b"source").unwrap();
    let input = std::fs::File::open(input.path()).unwrap();
    let input_fd = input.as_raw_fd();
    let mut command = Command::new(env!("CARGO_BIN_EXE_bennu-decoder"));
    command.args(["--self-test", name]);
    // SAFETY: fork 之后、exec 之前只调异步信号安全的 dup2。
    unsafe {
        command.pre_exec(move || {
            if libc::dup2(input_fd, bennu_decoder::self_test::INPUT_FD) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let Output { status, stdout, .. } = command.output().unwrap();
    if status.signal() == Some(libc::SIGSYS) {
        return Outcome::Killed;
    }
    assert!(status.success(), "{name}: {status:?}");
    let stdout = String::from_utf8(stdout).unwrap();
    match stdout.trim().split_once(' ') {
        Some(("refused", errno)) => Outcome::Refused(errno.parse().unwrap()),
        None if stdout.trim() == "allowed" => Outcome::Allowed,
        _ => panic!("{name}: unexpected output {stdout:?}"),
    }
}

#[test]
fn opening_any_path_is_refused() {
    assert_eq!(probe("open-file"), Outcome::Refused(libc::EACCES));
    assert_eq!(
        probe("open-proc-fd"),
        Outcome::Refused(libc::EACCES),
        "reopening the source through /proc must not give a writable or new handle"
    );
}

#[test]
fn no_sockets_can_be_created() {
    for name in ["tcp-socket", "unix-socket", "socketpair"] {
        assert_eq!(probe(name), Outcome::Refused(libc::EACCES), "{name}");
    }
}

#[test]
fn processes_signals_and_tracing_kill_the_decoder() {
    for name in ["exec", "fork", "kill", "ptrace", "chdir", "io-uring"] {
        assert_eq!(probe(name), Outcome::Killed, "{name}");
    }
}

#[test]
fn executable_memory_kills_the_decoder() {
    assert_eq!(probe("exec-memory"), Outcome::Killed);
    assert_eq!(probe("make-executable"), Outcome::Killed);
}

#[test]
fn the_source_file_cannot_be_changed() {
    assert_eq!(probe("fchmod-input"), Outcome::Killed);
    assert_eq!(probe("xattr-input"), Outcome::Killed);
    assert_eq!(probe("write-input"), Outcome::Refused(libc::EBADF));
}

#[test]
fn stat_by_path_kills_the_decoder() {
    assert_eq!(probe("stat-path"), Outcome::Killed);
}

#[test]
fn threads_still_work() {
    assert_eq!(probe("thread"), Outcome::Allowed);
}
