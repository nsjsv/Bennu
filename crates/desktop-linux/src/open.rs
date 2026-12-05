use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};

use thiserror::Error;
use tokio::process::Command;

use crate::desktop_entries::{desktop_entry_requires_terminal, read_desktop_entry_text};
use crate::terminal_emulators::{terminal_launcher, TerminalChoice};

const XDG_OPEN: &str = "xdg-open";
const XDG_MIME: &str = "xdg-mime";

#[derive(Debug, Error)]
pub enum OpenError {
    #[error("could not start xdg-open for {path:?}: {source}")]
    Spawn {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("xdg-open failed for {path:?} with status {status}")]
    Failed { path: PathBuf, status: ExitStatus },
    #[error("could not start terminal opener for {path:?}: {source}")]
    TerminalSpawn {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "could not find a usable terminal emulator ({terminal}) to open {path:?} with {desktop_id}"
    )]
    TerminalUnavailable {
        path: PathBuf,
        desktop_id: String,
        terminal: TerminalChoice,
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
    let status = Command::new(XDG_OPEN)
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

pub async fn open_path(path: impl AsRef<Path>) -> Result<(), OpenError> {
    open_path_with_terminal_emulator(path, &TerminalChoice::Automatic).await
}

pub async fn open_path_with_terminal_emulator(
    path: impl AsRef<Path>,
    terminal: &TerminalChoice,
) -> Result<(), OpenError> {
    let path = path.as_ref().to_path_buf();
    if let Some(desktop_id) = terminal_default_desktop_id(&path).await {
        return open_terminal_default_application(&path, desktop_id, terminal).await;
    }

    open_path_with_opener(path.as_ref(), OsStr::new(XDG_OPEN)).await
}

pub async fn open_terminal_at_directory(
    directory: impl AsRef<Path>,
    terminal: &TerminalChoice,
) -> Result<(), OpenError> {
    let directory = directory.as_ref().to_path_buf();
    let launcher = terminal_launcher(terminal).await.ok_or_else(|| {
        OpenError::TerminalDirectoryUnavailable {
            path: directory.clone(),
            terminal: terminal.clone(),
        }
    })?;
    launcher
        .directory_command(&directory)
        .spawn()
        .map_err(|source| OpenError::TerminalSpawn {
            path: directory,
            source,
        })?;
    Ok(())
}

async fn terminal_default_desktop_id(path: &Path) -> Option<String> {
    let mime_type = query_file_mime_type(path).await?;
    let desktop_id = query_default_desktop_id(&mime_type).await?;
    let desktop_entry = read_desktop_entry_text(&desktop_id).await?;
    desktop_entry_requires_terminal(&desktop_entry).then_some(desktop_id)
}

pub(crate) async fn query_file_mime_type(path: &Path) -> Option<String> {
    let output = Command::new(XDG_MIME)
        .arg("query")
        .arg("filetype")
        .arg(path.as_os_str())
        .output()
        .await
        .ok()?;
    successful_command_output(output)
}

pub(crate) async fn query_default_desktop_id(mime_type: &str) -> Option<String> {
    let output = Command::new(XDG_MIME)
        .arg("query")
        .arg("default")
        .arg(mime_type)
        .output()
        .await
        .ok()?;
    successful_command_output(output)
}

fn successful_command_output(output: std::process::Output) -> Option<String> {
    if !output.status.success() {
        return None;
    }

    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!value.is_empty()).then_some(value)
}

async fn open_terminal_default_application(
    path: &Path,
    desktop_id: String,
    terminal: &TerminalChoice,
) -> Result<(), OpenError> {
    let launcher =
        terminal_launcher(terminal)
            .await
            .ok_or_else(|| OpenError::TerminalUnavailable {
                path: path.to_path_buf(),
                desktop_id,
                terminal: terminal.clone(),
            })?;
    // Terminal=true 的默认程序（例如 vim.desktop）需要真实终端承载；
    // 在终端里继续交给 xdg-open，保留系统 MIME 关联选择。
    launcher
        .run_command(XDG_OPEN, [path.as_os_str()])
        .spawn()
        .map_err(|source| OpenError::TerminalSpawn {
            path: path.to_path_buf(),
            source,
        })?;
    Ok(())
}

async fn open_path_with_opener(path: &Path, opener: &OsStr) -> Result<(), OpenError> {
    let path = path.to_path_buf();
    let status = open_command(opener, &path)
        .status()
        .await
        .map_err(|source| OpenError::Spawn {
            path: path.clone(),
            source,
        })?;

    if status.success() {
        Ok(())
    } else {
        Err(OpenError::Failed { path, status })
    }
}

fn open_command(opener: &OsStr, path: &Path) -> Command {
    let mut command = Command::new(opener);
    command
        .arg(path.as_os_str())
        // xdg-open 可能回退到 vim/nvim 这类终端应用，不能继承启动器所在终端。
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use tempfile::tempdir;

    use super::*;

    #[tokio::test]
    async fn open_path_disconnects_stdio_from_launcher_terminal() {
        let dir = tempdir().unwrap();
        let opener = dir.path().join("fake-open");
        let report = dir.path().join("stdio-report");

        fs::write(
            &opener,
            r#"#!/bin/sh
exec 3>"$1"
readlink "/proc/$$/fd/0" >&3
readlink "/proc/$$/fd/1" >&3
readlink "/proc/$$/fd/2" >&3
"#,
        )
        .unwrap();
        let mut permissions = fs::metadata(&opener).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&opener, permissions).unwrap();

        open_path_with_opener(&report, opener.as_os_str())
            .await
            .unwrap();

        let targets = fs::read_to_string(report).unwrap();
        assert_eq!(targets.lines().collect::<Vec<_>>(), ["/dev/null"; 3]);
    }

    #[test]
    fn desktop_entry_requires_terminal_reads_desktop_entry_group() {
        let desktop_entry = r#"
[Desktop Entry]
Name=Vim
Terminal=true
Exec=vim %F

[Desktop Action New]
Terminal=false
"#;

        assert!(desktop_entry_requires_terminal(desktop_entry));
    }

    #[test]
    fn desktop_entry_requires_terminal_ignores_other_groups() {
        let desktop_entry = r#"
[Desktop Action New]
Terminal=true

[Desktop Entry]
Name=Graphical Editor
Terminal=false
Exec=editor %F
"#;

        assert!(!desktop_entry_requires_terminal(desktop_entry));
    }
}
