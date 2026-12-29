//! 运行用户自己的程序和脚本：程序直接起，脚本在设置里选的终端里跑。

use bennu_localization::io_error_text;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use bennu_subprocess::{outside_command, outside_window_command};
use bennu_tondo::launch_errors::open_error_text;
use desktop_linux::{LaunchContext, TerminalChoice};
use file_core::native_program::is_native_program;
use file_operations::program_exit_reason;
use tokio::process::Command;

use crate::app::asks::path_name;
use crate::app::programs::ProgramMessage;
use crate::model::Message;
use crate::task::{launching, Task};

/// 起来以后这么久还在，就当起来了；之后它怎么退是它自己的事。
const STARTING: Duration = Duration::from_secs(5);
/// 出错时要它最后说的这么多。
const LAST_WORDS_BYTES: &str = "4096";
/// 动态库和程序是同一种文件，类型库按名字把它们分开。
const SHARED_LIBRARY: &str = "application/x-sharedlib";
const OWNER_MAY_RUN: u32 = 0o100;
const ANYONE_MAY_RUN: u32 = 0o111;

/// 跑完停住，不然终端跟着关掉，说了什么来不及看。
const RUN_AND_WAIT: &str = r#"cd -- "$1" && "$2"
ended=$?
if [ "$ended" -eq 0 ]; then printf '\n%s' "$3"; else printf "\n$4" "$ended"; fi
read -r _"#;

/// 双击的是个程序，又没有别的程序认领它：运不运行由用户定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OfferedProgram {
    pub(crate) path: PathBuf,
    /// 谁都没有执行权限（刚下载的多半这样），要先加上。
    pub(crate) needs_permission: bool,
}

/// `path` 是程序时问要不要运行它要的那些；`mime_type` 是类型库判的。
pub(super) async fn offered_program(
    path: PathBuf,
    mime_type: &str,
) -> Result<Option<OfferedProgram>, String> {
    if mime_type == SHARED_LIBRARY {
        return Ok(None);
    }
    in_background(move || {
        if !is_native_program(&path)? {
            return Ok(None);
        }
        let mode = std::fs::metadata(&path)?.permissions().mode();
        Ok(Some(OfferedProgram {
            path,
            needs_permission: mode & ANYONE_MAY_RUN == 0,
        }))
    })
    .await
}

/// 用户点了「运行」「允许并运行」。
pub(crate) fn run_offered_program_command(program: OfferedProgram) -> Task<Message> {
    finishing(async move |token| {
        let path = program.path;
        if program.needs_permission {
            let allowed = path.clone();
            in_background(move || allow_owner_to_run(&allowed))
                .await
                .map_err(|reason| tr!("Could not allow %1 to run: %2", path_name(&path), reason))?;
        }
        start_program(&path, STARTING, token.as_deref()).await
    })
}

/// 右键「运行」。
pub(crate) fn run_file_command(path: PathBuf, terminal: TerminalChoice) -> Task<Message> {
    finishing(async move |activation_token| {
        let looked_at = path.clone();
        if in_background(move || is_native_program(&looked_at)).await? {
            return start_program(&path, STARTING, activation_token.as_deref()).await;
        }
        let context = LaunchContext {
            terminal,
            activation_token,
        };
        desktop_linux::run_in_terminal(&path_name(&path), &script_in_terminal(&path), &context)
            .await
            .map_err(|error| open_error_text(&error))
    })
}

fn finishing<F>(run: impl FnOnce(Option<String>) -> F + Send + 'static) -> Task<Message>
where
    F: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    launching(run, |result| {
        Message::Program(ProgramMessage::Started(result))
    })
}

async fn in_background<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .expect("放到后台做的那件事不会崩")
        .map_err(|error| io_error_text(&error))
}

fn allow_owner_to_run(path: &Path) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(permissions.mode() | OWNER_MAY_RUN);
    std::fs::set_permissions(path, permissions)
}

/// 在它自己的文件夹里起。`starting` 这段时间里出错退出的（缺库最常见）报它最后说的话。
async fn start_program(
    path: &Path,
    starting: Duration,
    launch_token: Option<&str>,
) -> Result<(), String> {
    let name = path_name(path);
    let not_started = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::PermissionDenied => tr!(
            "%1 is not allowed to run: its permissions or the drive it is on forbid it",
            name
        ),
        _ => tr!("Could not start %1: %2", name, io_error_text(&error)),
    };
    // 错误输出交给 `tail` 收着、只留结尾。不自己收：Bennu 先退出的话管道就断了，
    // 程序再写一句就会被 SIGPIPE 杀掉。
    let mut last_words = Command::from(outside_command("tail"))
        .args(["-c", LAST_WORDS_BYTES])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|error| tr!("Could not start %1: %2", "tail", error))?;
    let errors: Stdio = last_words
        .stdin
        .take()
        .expect("刚接了管道")
        .try_into()
        .map_err(not_started)?;
    let mut command = Command::from(outside_window_command(path, launch_token));
    command
        .current_dir(path.parent().expect("文件都在一个文件夹里"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(errors)
        .process_group(0);
    // 收错误输出的跟着程序走：留在 Bennu 那一组里的话，Bennu 关了那一组还在。
    let mut program = desktop_linux::spawn_in_own_scope(&mut command, &name, &[&last_words])
        .map_err(not_started)?;
    // 它还拿着错误输出的那一头，不放掉的话 `tail` 等不到头。
    drop(command);
    let Ok(ended) = tokio::time::timeout(starting, program.wait()).await else {
        return Ok(());
    };
    let status = ended.map_err(not_started)?;
    if status.success() {
        return Ok(());
    }
    // 它留下的别的进程还占着错误输出时等不到头，那就只说怎么退的。
    let said = tokio::time::timeout(starting, last_words.wait_with_output()).await;
    let said = match said {
        Ok(output) => output.map_err(|error| error.to_string())?.stdout,
        Err(_still_open) => Vec::new(),
    };
    Err(program_exit_reason(&name, status, &said))
}

/// 从脚本自己的文件夹里跑它的命令。
fn script_in_terminal(path: &Path) -> Vec<OsString> {
    let folder = path.parent().expect("文件都在一个文件夹里");
    let words: [OsString; 8] = [
        "/bin/sh".into(),
        "-c".into(),
        RUN_AND_WAIT.into(),
        "sh".into(),
        folder.into(),
        path.into(),
        tr!("Finished. Press Enter to close.").into(),
        tr!("Ended with status %1. Press Enter to close.", "%d").into(),
    ];
    words.into()
}

#[cfg(test)]
#[path = "run_program_tests.rs"]
mod tests;
