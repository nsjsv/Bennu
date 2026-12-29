use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::*;

/// 由别的进程写出来：自己写的话，写着的时候别的测试起了进程，这份就「正被写着」，跑不了。
fn script(folder: &Path, name: &str, text: &str) -> PathBuf {
    let path = folder.join(name);
    let mut install = std::process::Command::new("install")
        .args(["-m", "755", "/dev/stdin"])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    install
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    assert!(install.wait().unwrap().success());
    path
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

#[tokio::test]
async fn a_program_that_ends_at_once_says_why() {
    let folder = tempfile::tempdir().unwrap();
    let fails = script(
        folder.path(),
        "tool",
        "#!/bin/sh\necho starting >&2\necho 'libfuse.so.2 is missing' >&2\nexit 127\n",
    );

    let error = start_program(&fails, STARTING, None).await.unwrap_err();

    assert!(error.contains("tool exited with status 127"), "{error}");
    assert!(error.contains("libfuse.so.2 is missing"), "{error}");
}

#[tokio::test]
async fn a_program_starts_in_its_own_folder() {
    let folder = tempfile::tempdir().unwrap();
    let program = script(folder.path(), "tool", "#!/bin/sh\npwd > where\n");

    start_program(&program, STARTING, None).await.unwrap();

    let ran_in = std::fs::read_to_string(folder.path().join("where")).unwrap();
    assert_eq!(
        Path::new(ran_in.trim_end()),
        folder.path().canonicalize().unwrap()
    );
}

/// 起来以后就不管它了（等于 Bennu 自己先退出）：它接着往错误输出里写，不会因此被杀掉。
#[tokio::test]
async fn a_running_program_may_keep_talking_after_nobody_listens() {
    let folder = tempfile::tempdir().unwrap();
    let program = script(
        folder.path(),
        "tool",
        "#!/bin/sh\nsleep 0.3\nseq 1 50000 >&2 && touch still-alive\n",
    );

    start_program(&program, Duration::from_millis(50), None)
        .await
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    while !folder.path().join("still-alive").exists() {
        assert!(Instant::now() < deadline, "the program was stopped");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[test]
fn allowing_a_program_adds_only_the_owners_permission() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("tool");
    std::fs::write(&path, "").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();

    allow_owner_to_run(&path).unwrap();

    assert_eq!(mode(&path), 0o740);
}

#[tokio::test]
async fn only_programs_are_offered_and_looking_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let copy = |name: &str, mode: u32| {
        let path = folder.path().join(name);
        std::fs::copy("/proc/self/exe", &path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    };
    let executable = "application/x-executable";

    let downloaded = copy("downloaded", 0o644);
    let offered = offered_program(downloaded.clone(), executable).await;
    assert_eq!(
        offered,
        Ok(Some(OfferedProgram {
            path: downloaded.clone(),
            needs_permission: true
        }))
    );
    assert_eq!(mode(&downloaded), 0o644);

    let allowed = offered_program(copy("allowed", 0o755), executable).await;
    assert!(!allowed.unwrap().unwrap().needs_permission);

    let library = offered_program(copy("libthing.so", 0o755), SHARED_LIBRARY).await;
    assert_eq!(library, Ok(None));
    let notes = folder.path().join("notes");
    std::fs::write(&notes, "#!/bin/sh\necho just a script\n").unwrap();
    assert_eq!(offered_program(notes, "text/x-shellscript").await, Ok(None));
}

/// 终端里那一头：在脚本自己的文件夹里跑，说了什么留着，跑完等一下回车。
#[test]
fn a_script_in_a_terminal_stays_until_enter_is_pressed() {
    let folder = tempfile::tempdir().unwrap();
    let run = |text: &str| {
        let path = script(folder.path(), "it's $HOME.sh", text);
        let command = script_in_terminal(&path);
        let mut shell = std::process::Command::new(&command[0])
            .args(&command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(shell.try_wait().unwrap().is_none(), "it did not wait");
        shell.stdin.take().unwrap().write_all(b"\n").unwrap();
        String::from_utf8(shell.wait_with_output().unwrap().stdout).unwrap()
    };

    let place = folder.path().canonicalize().unwrap();
    assert_eq!(
        run("#!/bin/sh\npwd\n"),
        format!("{}\n\nFinished. Press Enter to close.", place.display())
    );
    assert_eq!(
        run("#!/bin/sh\necho oops\nexit 3\n"),
        "oops\n\nEnded with status 3. Press Enter to close."
    );
}
