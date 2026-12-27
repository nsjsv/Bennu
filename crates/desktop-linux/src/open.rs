use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};

use bennu_subprocess::outside_command;
use thiserror::Error;
use tokio::process::Command;

use crate::gio_runtime::GioRuntimeError;
use crate::program_scope::spawn_in_own_scope;
use crate::terminal_emulators::{terminal_launcher, TerminalChoice};

const XDG_OPEN: &str = "xdg-open";

/// 打开文件、把文件交给程序、开终端失败的原因；文案原样给用户看。
#[derive(Debug, Error)]
pub enum OpenError {
    #[error(transparent)]
    Runtime(#[from] GioRuntimeError),
    #[error("no application is set to open {mime_type} files such as {path:?}")]
    NoDefaultApplication { path: PathBuf, mime_type: String },
    #[error("application {desktop_id} is no longer installed")]
    ApplicationUnavailable { desktop_id: String },
    #[error("{command_line:?} is not a usable command: {reason}")]
    InvalidCommand {
        command_line: String,
        reason: String,
    },
    #[error("could not start {application}: {reason}")]
    Launch { application: String, reason: String },
    #[error(
        "opened with {application}, but could not make it the default for {mime_type}: {reason}"
    )]
    DefaultNotSaved {
        application: String,
        mime_type: String,
        reason: String,
    },
    #[error("could not find a usable terminal emulator ({terminal}) to run {application}")]
    TerminalUnavailable {
        application: String,
        terminal: TerminalChoice,
    },
    #[error("could not start terminal opener for {path:?}: {source}")]
    TerminalSpawn {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not find a usable terminal emulator ({terminal}) to open terminal at {path:?}")]
    TerminalDirectoryUnavailable {
        path: PathBuf,
        terminal: TerminalChoice,
    },
}

/// URL 不是文件系统路径，单独建错误概念，避免把链接伪装成 Path 复用 OpenError。
#[derive(Debug, Error)]
pub enum UrlOpenError {
    #[error("could not start xdg-open for {url:?}: {source}")]
    Spawn {
        url: String,
        #[source]
        source: std::io::Error,
    },
    #[error("xdg-open failed for {url:?} with status {status}")]
    Failed { url: String, status: ExitStatus },
}

pub async fn open_url(url: &str) -> Result<(), UrlOpenError> {
    let status = Command::from(outside_command(XDG_OPEN))
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map_err(|source| UrlOpenError::Spawn {
            url: url.to_owned(),
            source,
        })?;

    if status.success() {
        Ok(())
    } else {
        Err(UrlOpenError::Failed {
            url: url.to_owned(),
            status,
        })
    }
}

pub async fn open_terminal_at_directory(
    directory: impl AsRef<Path>,
    terminal: &TerminalChoice,
) -> Result<(), OpenError> {
    let directory = directory.as_ref().to_path_buf();
    let launcher = terminal_launcher(terminal).await?.ok_or_else(|| {
        OpenError::TerminalDirectoryUnavailable {
            path: directory.clone(),
            terminal: terminal.clone(),
        }
    })?;
    let mut command = launcher.directory_command(&directory);
    spawn_in_own_scope(&mut command, &launcher.application, &[]).map_err(|source| {
        OpenError::TerminalSpawn {
            path: directory,
            source,
        }
    })?;
    Ok(())
}

/// 在 `terminal` 里跑 `command`（程序和它的参数，不经 shell）；`name` 是出错时怎么叫它。
pub async fn run_in_terminal(
    name: &str,
    command: &[OsString],
    terminal: &TerminalChoice,
) -> Result<(), OpenError> {
    let launcher =
        terminal_launcher(terminal)
            .await?
            .ok_or_else(|| OpenError::TerminalUnavailable {
                application: name.to_owned(),
                terminal: terminal.clone(),
            })?;
    let mut command = launcher.running_command(command);
    spawn_in_own_scope(&mut command, name, &[]).map_err(|source| OpenError::Launch {
        application: name.to_owned(),
        reason: source.to_string(),
    })?;
    Ok(())
}
