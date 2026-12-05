//! 外部终端：系统里装了哪些（`.desktop` 的 `Categories` 含 `TerminalEmulator`）、用哪个、怎么起。
//! 怎么起由终端自己的 `.desktop` 声明（Default Terminal Execution 规范的键，规范还在提议阶段，带 `X-`）。

use std::collections::HashSet;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use crate::command_line::split_command_line;
use crate::desktop_entries::applications_directories;
use crate::desktop_file::DesktopFile;
use crate::open::query_default_desktop_id;

const DESKTOP_ENTRY: &str = "Desktop Entry";
const TERMINAL_CATEGORY: &str = "TerminalEmulator";
/// 系统设的默认终端记在这个类型的默认程序上。
const DEFAULT_TERMINAL_SCHEME: &str = "x-scheme-handler/terminal";
const XDG_TERMINAL_EXEC: &str = "xdg-terminal-exec";
const AUTOMATIC_CONFIG_VALUE: &str = "auto";
/// 偏好库里存的默认值一直是这样写的（存储格式冻结，改不了）。
const STORED_DEFAULT_AUTOMATIC_VALUE: &str = "automatic";
const DEFAULT_EXEC_ARGUMENT: &str = "-e";
/// 规范定稿前的写法和更早的旧写法都有终端在用，先找到的算数；值可以是空的（命令直接跟在后面）。
const EXEC_ARGUMENT_KEYS: [&str; 4] = [
    "X-TerminalArgExec",
    "TerminalArgExec",
    "X-ExecArg",
    "ExecArg",
];
const DIRECTORY_ARGUMENT_KEYS: [&str; 2] = ["X-TerminalArgDir", "TerminalArgDir"];
/// 带着终端分类、却不是一开就有窗口的终端：下拉式的、只用来打开文件的、后台服务、要服务先起来的客户端。
const NOT_STANDALONE_TERMINALS: [&str; 4] = [
    "org.kde.yakuake.desktop",
    "kitty-open.desktop",
    "foot-server.desktop",
    "footclient.desktop",
];
/// 这些终端的 `.desktop` 没声明运行命令的参数，又不吃 `-e`。
const UNDECLARED_EXEC_ARGUMENTS: [(&str, &str); 11] = [
    ("com.raggesilver.BlackBox.desktop", "-c"),
    ("contour.desktop", "execute"),
    ("deepin-terminal.desktop", "-x"),
    ("io.elementary.terminal.desktop", "-x"),
    ("org.codeberg.dnkl.foot.desktop", "--"),
    ("org.gnome.Terminal.desktop", "--"),
    ("kitty.desktop", "--"),
    ("mate-terminal.desktop", "-x"),
    ("roxterm.desktop", "-x"),
    ("terminator.desktop", "-x"),
    ("xfce4-terminal.desktop", "-x"),
];

/// 设置里选的外部终端。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalChoice {
    /// 系统设的默认终端 → `xdg-terminal-exec` → 找到的第一个。
    Automatic,
    /// 某个终端的 desktop ID，例如 `com.system76.CosmicTerm.desktop`。
    DesktopEntry(String),
}

impl TerminalChoice {
    pub fn config_value(&self) -> &str {
        match self {
            Self::Automatic => AUTOMATIC_CONFIG_VALUE,
            Self::DesktopEntry(desktop_id) => desktop_id,
        }
    }

    pub fn from_config_value(value: &str) -> Option<Self> {
        if value == AUTOMATIC_CONFIG_VALUE || value == STORED_DEFAULT_AUTOMATIC_VALUE {
            return Some(Self::Automatic);
        }
        if value.ends_with(".desktop") {
            return Some(Self::DesktopEntry(value.to_owned()));
        }
        Self::from_command_name(value)
    }

    /// 以前存的是写死的那几个终端的命令名；换成它们自己发布的 `.desktop` ID，升级后还是同一个终端。
    fn from_command_name(command: &str) -> Option<Self> {
        let desktop_id = match command {
            XDG_TERMINAL_EXEC => return Some(Self::Automatic),
            "kitty" => "kitty.desktop",
            "ghostty" => "com.mitchellh.ghostty.desktop",
            "alacritty" => "Alacritty.desktop",
            "foot" => "foot.desktop",
            "wezterm" => "org.wezfurlong.wezterm.desktop",
            "gnome-terminal" => "org.gnome.Terminal.desktop",
            "konsole" => "org.kde.konsole.desktop",
            "xfce4-terminal" => "xfce4-terminal.desktop",
            "xterm" => "xterm.desktop",
            _ => return None,
        };
        Some(Self::DesktopEntry(desktop_id.to_owned()))
    }
}

impl fmt::Display for TerminalChoice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.config_value())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledTerminal {
    pub desktop_id: String,
    pub name: String,
}

/// 系统里装了的终端，按名字排好。`languages` 是程序名的本地化标签，先具体后笼统。
pub async fn installed_terminals(languages: &'static [&'static str]) -> Vec<InstalledTerminal> {
    tokio::task::spawn_blocking(move || {
        let mut terminals = scan_terminals(&applications_directories(), languages)
            .into_iter()
            .map(|terminal| InstalledTerminal {
                desktop_id: terminal.desktop_id,
                name: terminal.name,
            })
            .collect::<Vec<_>>();
        terminals.sort_by_cached_key(|terminal| terminal.name.to_lowercase());
        terminals
    })
    .await
    .unwrap_or_default()
}

/// 用 `choice` 起一个能用的终端；找不到为 None。
pub(crate) async fn terminal_launcher(choice: &TerminalChoice) -> Option<TerminalLauncher> {
    let default_desktop_id = match choice {
        TerminalChoice::Automatic => query_default_desktop_id(DEFAULT_TERMINAL_SCHEME).await,
        TerminalChoice::DesktopEntry(_) => None,
    };
    let choice = choice.clone();
    tokio::task::spawn_blocking(move || {
        let terminals = scan_terminals(&applications_directories(), &[]);
        match choice {
            TerminalChoice::Automatic => automatic_launcher(
                terminals,
                default_desktop_id.as_deref(),
                program_exists(XDG_TERMINAL_EXEC),
            ),
            TerminalChoice::DesktopEntry(desktop_id) => terminals
                .into_iter()
                .find(|terminal| terminal.desktop_id == desktop_id)
                .map(|terminal| terminal.launcher),
        }
    })
    .await
    .ok()
    .flatten()
}

fn automatic_launcher(
    terminals: Vec<ScannedTerminal>,
    default_desktop_id: Option<&str>,
    xdg_terminal_exec_installed: bool,
) -> Option<TerminalLauncher> {
    let default = default_desktop_id.and_then(|desktop_id| {
        terminals
            .iter()
            .position(|terminal| terminal.desktop_id == desktop_id)
    });
    if default.is_none() && xdg_terminal_exec_installed {
        // 它按桌面和用户的 xdg-terminals.list 自己挑，运行的命令直接跟在后面。
        return Some(TerminalLauncher {
            program: XDG_TERMINAL_EXEC.to_owned(),
            program_arguments: Vec::new(),
            exec_argument: None,
            directory_argument: None,
        });
    }
    terminals
        .into_iter()
        .nth(default.unwrap_or(0))
        .map(|terminal| terminal.launcher)
}

struct ScannedTerminal {
    desktop_id: String,
    name: String,
    launcher: TerminalLauncher,
}

/// 每个目录只看一层，目录内按 ID 排序；同一个 ID 先出现的算数，后面目录里的不再看（用户自己的
/// `Hidden=true` 能盖住系统的）。
fn scan_terminals(directories: &[PathBuf], languages: &[&str]) -> Vec<ScannedTerminal> {
    let mut seen = HashSet::new();
    let mut terminals = Vec::new();
    for directory in directories {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        let mut desktop_ids = entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|file_name| file_name.ends_with(".desktop"))
            .collect::<Vec<_>>();
        desktop_ids.sort();
        for desktop_id in desktop_ids {
            if !seen.insert(desktop_id.clone()) {
                continue;
            }
            let Ok(text) = fs::read_to_string(directory.join(&desktop_id)) else {
                continue;
            };
            // 几百个程序里终端就几个，先粗筛再交给 GKeyFile 解析。
            if !text.contains(TERMINAL_CATEGORY) {
                continue;
            }
            let Ok(entry) = DesktopFile::parse(&text) else {
                continue;
            };
            if let Some(launcher) = standalone_terminal_launcher(&desktop_id, &entry) {
                terminals.push(ScannedTerminal {
                    name: entry
                        .localized(DESKTOP_ENTRY, "Name", languages.first().copied())
                        .unwrap_or_else(|| desktop_id.trim_end_matches(".desktop").to_owned()),
                    desktop_id,
                    launcher,
                });
            }
        }
    }
    terminals
}

fn standalone_terminal_launcher(desktop_id: &str, entry: &DesktopFile) -> Option<TerminalLauncher> {
    let is_flag_set = |key| entry.value(DESKTOP_ENTRY, key).as_deref() == Some("true");
    let is_standalone_terminal = entry.value(DESKTOP_ENTRY, "Type").as_deref()
        == Some("Application")
        && entry
            .list(DESKTOP_ENTRY, "Categories")
            .iter()
            .any(|category| category == TERMINAL_CATEGORY)
        && !is_flag_set("Hidden")
        && !is_flag_set("NoDisplay")
        && !NOT_STANDALONE_TERMINALS.contains(&desktop_id)
        && entry
            .value(DESKTOP_ENTRY, "TryExec")
            .is_none_or(|program| program_exists(&program));
    if !is_standalone_terminal {
        return None;
    }
    let mut exec = split_command_line(&entry.value(DESKTOP_ENTRY, "Exec")?)
        .ok()?
        .into_iter()
        .filter_map(without_field_codes);
    let program = exec.next()?;
    let exec_argument = first_declared(entry, &EXEC_ARGUMENT_KEYS)
        .or_else(|| {
            UNDECLARED_EXEC_ARGUMENTS
                .iter()
                .find(|(id, _)| *id == desktop_id)
                .map(|(_, argument)| (*argument).to_owned())
        })
        .unwrap_or_else(|| DEFAULT_EXEC_ARGUMENT.to_owned());
    Some(TerminalLauncher {
        program,
        program_arguments: exec.collect(),
        exec_argument: (!exec_argument.is_empty()).then_some(exec_argument),
        directory_argument: first_declared(entry, &DIRECTORY_ARGUMENT_KEYS)
            .filter(|argument| !argument.is_empty()),
    })
}

fn first_declared(entry: &DesktopFile, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| entry.value(DESKTOP_ENTRY, key))
}

/// 去掉 Exec 里的字段码：文件、链接是「用它打开文件」时才有的，图标、名字、自身路径起终端用不上。
/// 整段只有字段码的参数整个不要；`%%` 是字面的 `%`。
fn without_field_codes(argument: String) -> Option<String> {
    if !argument.contains('%') {
        return Some(argument);
    }
    let mut cleaned = String::with_capacity(argument.len());
    let mut characters = argument.chars();
    while let Some(character) = characters.next() {
        if character != '%' {
            cleaned.push(character);
        } else if characters.next() == Some('%') {
            cleaned.push('%');
        }
    }
    (!cleaned.is_empty()).then_some(cleaned)
}

/// `TryExec` 和 `xdg-terminal-exec`：带 `/` 的是路径，否则在 PATH 里找。
fn program_exists(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).is_file();
    }
    env::var_os("PATH").is_some_and(|search_path| {
        env::split_paths(&search_path).any(|directory| directory.join(program).is_file())
    })
}

/// 一个能起的终端：它自己的命令行，运行命令前要加的参数，指定工作目录的参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TerminalLauncher {
    program: String,
    program_arguments: Vec<String>,
    exec_argument: Option<String>,
    directory_argument: Option<String>,
}

impl TerminalLauncher {
    /// 在 `directory` 开一个终端。没声明目录参数的终端靠继承工作目录。
    pub(crate) fn directory_command(&self, directory: &Path) -> Command {
        let mut command = self.terminal_command();
        if let Some(argument) = &self.directory_argument {
            if argument.ends_with('=') {
                let mut joined = OsString::from(argument);
                joined.push(directory);
                command.arg(joined);
            } else {
                command.arg(argument).arg(directory);
            }
        }
        command.current_dir(directory);
        command
    }

    /// 在终端里跑 `program arguments…`。
    pub(crate) fn run_command<'a>(
        &self,
        program: &str,
        arguments: impl IntoIterator<Item = &'a OsStr>,
    ) -> Command {
        let mut command = self.terminal_command();
        command
            .args(self.exec_argument.as_slice())
            .arg(program)
            .args(arguments);
        command
    }

    fn terminal_command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(&self.program_arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }
}

#[cfg(test)]
#[path = "terminal_emulators_tests.rs"]
mod tests;
