//! 红队：`bennu-confine` 限制下的工具试几件 `tests/confinement.rs` 没覆盖的事（替身工具同一个
//! `bennu-confine-probe`）。结果记在 `.trellis/tasks/11-28-preview-isolation/research/red-team.md`。

use std::process::{Command, Output};

const LAUNCHER: &str = env!("CARGO_BIN_EXE_bennu-confine");
const PAYLOAD: &str = env!("CARGO_BIN_EXE_bennu-confine-probe");

fn confined(flags: &[&str], payload_args: &[&str]) -> Output {
    Command::new(LAUNCHER)
        .args(flags)
        .arg("--")
        .arg(PAYLOAD)
        .args(payload_args)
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

/// 自己只读打开一个 `--read` 给的文件，再按 `/proc/self/fd/<n>` 重新以可写方式打开：不能因为
/// 「只是换个路径打开同一个 fd」就从只读升级成可写。
#[test]
fn reopening_a_read_only_fd_through_proc_self_fd_does_not_grant_write() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.txt");
    std::fs::write(&input, "x").unwrap();
    let output = confined(
        &["--read", input.to_str().unwrap()],
        &["reopen-for-write", input.to_str().unwrap()],
    );
    assert_denied(&output);
}

/// `TIOCSTI`（往终端输入队列塞字符，经典的终端注入手法）在 `bennu-confine` 的拒绝表里；用一个无效
/// fd（99）试，这样区分得出「被 seccomp 拦下返回 ENOSYS」和「穿过了过滤器、只是因为 fd 不对失败」。
#[test]
fn tiocsti_ioctl_is_refused_before_the_kernel_even_checks_the_fd() {
    assert_denied(&confined(&[], &["terminal-injection"]));
}

/// `mount` 在拒绝表里；非特权用户本来也挂不了，这里主要留个记录，不代表 seccomp 单独起了作用。
#[test]
fn mount_is_refused() {
    assert_denied(&confined(&[], &["mount"]));
}

/// `perf_event_open` 在拒绝表里。
#[test]
fn perf_event_open_is_refused() {
    assert_denied(&confined(&[], &["perf-event"]));
}

/// 在可写目录里建一个指向目录外的符号链接，再打开它：landlock 应该按链接解析出来的真实路径判权限。
#[test]
fn a_symlink_inside_the_writable_directory_cannot_reach_outside_it() {
    let directory = tempfile::tempdir().unwrap();
    let write_dir = directory.path().join("out");
    std::fs::create_dir(&write_dir).unwrap();
    let secret_dir = directory.path().join("secret");
    std::fs::create_dir(&secret_dir).unwrap();
    let secret = secret_dir.join("id_ed25519");
    std::fs::write(&secret, "secret").unwrap();

    let output = confined(
        &["--write", write_dir.to_str().unwrap()],
        &[
            "symlink-out",
            write_dir.to_str().unwrap(),
            secret.to_str().unwrap(),
        ],
    );
    assert_denied(&output);
}

/// 在可写目录里建一个指向目录外文件的硬链接。
#[test]
fn a_hardlink_inside_the_writable_directory_cannot_reach_outside_it() {
    let directory = tempfile::tempdir().unwrap();
    let write_dir = directory.path().join("out");
    std::fs::create_dir(&write_dir).unwrap();
    let outside = directory.path().join("outside.txt");
    std::fs::write(&outside, "x").unwrap();

    let output = confined(
        &["--write", write_dir.to_str().unwrap()],
        &[
            "hardlink-out",
            write_dir.to_str().unwrap(),
            outside.to_str().unwrap(),
        ],
    );
    assert_denied(&output);
}

/// 把可写目录里新建的文件 `rename` 到目录外。
#[test]
fn renaming_out_of_the_writable_directory_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let write_dir = directory.path().join("out");
    std::fs::create_dir(&write_dir).unwrap();
    let outside_target = directory.path().join("escaped.txt");

    let output = confined(
        &["--write", write_dir.to_str().unwrap()],
        &[
            "rename-out",
            write_dir.to_str().unwrap(),
            outside_target.to_str().unwrap(),
        ],
    );
    assert_denied(&output);
    assert!(!outside_target.exists());
}

/// `--read` 只放行给的那一个文件，同目录里的别的文件（哪怕紧挨着）读不到。
#[test]
fn siblings_of_a_read_only_file_are_not_readable() {
    let directory = tempfile::tempdir().unwrap();
    let allowed = directory.path().join("allowed.txt");
    std::fs::write(&allowed, "ok").unwrap();
    let sibling_secret = directory.path().join("sibling-secret.txt");
    std::fs::write(&sibling_secret, "secret").unwrap();

    let flags = ["--read", allowed.to_str().unwrap()];
    assert!(confined(&flags, &["read", allowed.to_str().unwrap()]).status.success());
    assert_denied(&confined(&flags, &["read", sibling_secret.to_str().unwrap()]));
}
