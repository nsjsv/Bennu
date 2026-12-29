//! 外部终端：系统里装了哪些（`.desktop` 的 `Categories` 含 `TerminalEmulator`）、用哪个、怎么起。
//! 装了哪些和打开方式用同一份 GIO 程序数据；怎么起由终端自己的 `.desktop` 声明（Default Terminal
//! Execution 规范的键，规范还在提议阶段，带 `X-`）。

use std::env;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use bennu_subprocess::{outside_command, outside_window_command};
use gio::glib;
use gio::prelude::*;
use gio_unix::DesktopAppInfo;
use tokio::process::Command;

use crate::applications::{application_name, command_argument};
use crate::command_line::split_command_line;
use crate::desktop_file::kconfig_unescape;
use crate::gio_runtime::{run_on_gio_thread, GioRuntimeError};

const TERMINAL_CATEGORY: &str = "TerminalEmulator";
/// 系统设的默认终端记在这个类型的默认程序上。
const DEFAULT_TERMINAL_SCHEME: &str = "x-scheme-handler/terminal";
const XDG_TERMINAL_EXEC: &str = "xdg-terminal-exec";
const X_TERMINAL_EMULATOR: &str = "x-terminal-emulator";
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
/// 按程序名（[`app_name`]）比：foot 1.18 及以前叫 `org.codeberg.dnkl.foot-server.desktop`，之后叫
/// `foot-server.desktop`，两种都有人在用；只写一种时另一种被当成终端，「自动」会挑中后台服务，
/// 开终端不出窗口也不报错（2026-12-07 B-017）。
const NOT_STANDALONE_TERMINALS: [&str; 4] = ["yakuake", "kitty-open", "foot-server", "footclient"];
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
    /// 优先用系统设置，没有设置时才按当前桌面挑。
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
    run_on_gio_thread(move |_| async move {
        let mut terminals = standalone_terminals()
            .into_iter()
            .map(|(app, terminal)| InstalledTerminal {
                desktop_id: terminal.desktop_id,
                name: application_name(app.upcast_ref(), languages),
            })
            .collect::<Vec<_>>();
        terminals.sort_by_cached_key(|terminal| terminal.name.to_lowercase());
        terminals
    })
    .await
    .unwrap_or_default()
}

/// 用 `choice` 起一个能用的终端；找不到为 None。
pub(crate) async fn terminal_launcher(
    choice: &TerminalChoice,
) -> Result<Option<TerminalLauncher>, GioRuntimeError> {
    let choice = choice.clone();
    run_on_gio_thread(move |_| async move { terminal_launcher_now(&choice) }).await
}

/// 同 `terminal_launcher`，给已经在 GIO 线程上的调用方。
pub(crate) fn terminal_launcher_now(choice: &TerminalChoice) -> Option<TerminalLauncher> {
    match choice {
        TerminalChoice::Automatic => automatic_launcher(),
        TerminalChoice::DesktopEntry(desktop_id) => DesktopAppInfo::new(desktop_id)
            .and_then(|app| standalone_terminal_launcher(desktop_id, &app))
            .or_else(|| {
                // 选的终端改了 desktop ID：用装着的同一个程序，设置里存的还是旧 ID。
                let terminals = standalone_terminals()
                    .into_iter()
                    .map(|(_, terminal)| terminal)
                    .collect::<Vec<_>>();
                let installed = resolve_terminal_id(
                    desktop_id,
                    terminals
                        .iter()
                        .map(|terminal| terminal.desktop_id.as_str()),
                )?
                .to_owned();
                terminals
                    .into_iter()
                    .find(|terminal| terminal.desktop_id == installed)
                    .map(|terminal| terminal.launcher)
            }),
    }
}

/// 设置里存的终端 `desktop_id` 是装着的哪一个：一模一样的那个，没有就是同一个程序换了 ID 的那个
/// （反向域名 ↔ 短名，例如 foot 1.19 把 `org.codeberg.dnkl.foot.desktop` 改成 `foot.desktop`）。
/// 起终端和设置页的选中项都按它认，两处不会对不上。
pub fn resolve_terminal_id<'a>(
    desktop_id: &str,
    installed: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let installed = installed.into_iter().collect::<Vec<_>>();
    installed
        .iter()
        .find(|candidate| **candidate == desktop_id)
        .or_else(|| {
            installed
                .iter()
                .find(|candidate| app_name(candidate) == app_name(desktop_id))
        })
        .copied()
}

/// desktop ID 里认程序的那一段：去掉 `.desktop`，反向域名取最后一段（`org.codeberg.dnkl.foot` →
/// `foot`）。同一个程序换名字时变的是前面的域名，这一段不变。
fn app_name(desktop_id: &str) -> &str {
    let stem = desktop_id.strip_suffix(".desktop").unwrap_or(desktop_id);
    stem.rsplit_once('.').map_or(stem, |(_, name)| name)
}

fn automatic_launcher() -> Option<TerminalLauncher> {
    let current = env::var_os("XDG_CURRENT_DESKTOP")
        .map(|names| names.to_string_lossy().to_ascii_uppercase());
    let desktops = current.iter().flat_map(|names| names.split(':'));
    gio::AppInfo::default_for_type(DEFAULT_TERMINAL_SCHEME, false)
        .and_then(|app| app.id())
        .as_deref()
        .and_then(shown_launcher)
        .or_else(|| {
            desktops.clone().find_map(|desktop| match desktop {
                "KDE" => terminal_from_kdeglobals(),
                "GNOME" => terminal_from_settings(),
                _ => None,
            })
        })
        .or_else(|| terminal_from_command(X_TERMINAL_EMULATOR))
        .or_else(|| terminal_from_command(XDG_TERMINAL_EXEC))
        .or_else(|| {
            desktops
                .flat_map(desktop_terminals)
                .find_map(|id| shown_launcher(id))
        })
        .or_else(|| {
            let (_, terminal) = standalone_terminals().into_iter().next()?;
            Some(terminal.launcher)
        })
}

fn desktop_terminals(desktop: &str) -> &'static [&'static str] {
    match desktop {
        "GNOME" | "GNOME-CLASSIC" | "GNOME-FLASHBACK" => &[
            "org.gnome.Console.desktop",
            "org.gnome.Ptyxis.desktop",
            "org.gnome.Terminal.desktop",
        ],
        "KDE" => &["org.kde.konsole.desktop"],
        "XFCE" => &["xfce4-terminal.desktop"],
        "MATE" => &["mate-terminal.desktop"],
        "LXDE" => &["lxterminal.desktop"],
        "LXQT" => &["qterminal.desktop"],
        "COSMIC" => &["com.system76.CosmicTerm.desktop"],
        "PANTHEON" => &["io.elementary.terminal.desktop"],
        "DDE" => &["deepin-terminal.desktop"],
        "UNITY" => &["org.gnome.Terminal.desktop"],
        _ => &[],
    }
}

fn shown_launcher(desktop_id: &str) -> Option<TerminalLauncher> {
    let app = DesktopAppInfo::new(desktop_id)?;
    if !app.should_show() {
        return None;
    }
    standalone_terminal_launcher(desktop_id, &app)
}

fn terminal_from_settings() -> Option<TerminalLauncher> {
    let schema = gio::SettingsSchemaSource::default()?
        .lookup("org.gnome.desktop.default-applications.terminal", true)?;
    if !schema.has_key("exec") {
        return None;
    }
    let settings = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
    terminal_from_command(settings.user_value("exec")?.str()?)
}

/// 只读当前组的两个键：别的组名可含 `][`，不能把整份文件当成 desktop 文件。
/// 这层偏好不可读或已失效时，继续找下一层的可用默认值。
fn terminal_from_kdeglobals() -> Option<TerminalLauncher> {
    std::iter::once(glib::user_config_dir())
        .chain(glib::system_config_dirs())
        .find_map(|directory| {
            let Ok(text) = std::fs::read_to_string(directory.join("kdeglobals")) else {
                return None;
            };
            let mut lines = text.lines().map(str::trim);
            lines.find(|line| *line == "[General]")?;
            let value = |key| {
                lines
                    .clone()
                    .take_while(|line| !line.starts_with('['))
                    .filter_map(|line| line.split_once('='))
                    .find(|(name, _)| name.trim_end() == key)
                    .map(|(_, raw)| kconfig_unescape(raw.trim()))
                    .filter(|value| !value.is_empty() && !value.contains('\0'))
            };
            value("TerminalService")
                .and_then(|mut id| {
                    if !id.ends_with(".desktop") {
                        id.push_str(".desktop");
                    }
                    shown_launcher(&id)
                })
                .or_else(|| terminal_from_command(&value("TerminalApplication")?))
        })
}

fn terminal_from_command(command: &str) -> Option<TerminalLauncher> {
    let (program, arguments) = terminal_exec(command)?;
    // 这两个只是替人起终端的：先认出是哪个终端、直接起它，系统监视器里才是它的名字和图标。认不出的还交给它们起。
    let (terminal, exec_argument) = match Path::new(&program).file_name()?.to_str()? {
        XDG_TERMINAL_EXEC if arguments.is_empty() => (preferred_terminal(&program), None),
        X_TERMINAL_EMULATOR if arguments.is_empty() => (
            registered_command(&program, &arguments),
            Some(DEFAULT_EXEC_ARGUMENT.to_owned()),
        ),
        _ => return registered_command(&program, &arguments),
    };
    terminal.or_else(|| {
        glib::find_program_in_path(&program)?;
        Some(TerminalLauncher {
            application: program.clone(),
            program,
            program_arguments: arguments,
            exec_argument,
            directory_argument: None,
        })
    })
}

/// `xdg-terminal-exec` 会起的那个终端。它自己起也要先这样找一遍，所以问了再直接起不会更慢。
fn preferred_terminal(program: &str) -> Option<TerminalLauncher> {
    const PRINT_ID: &str = "--print-id";
    let program = installed_program(program)?;
    // 0.13 以前的不认这个选项，会当成要跑的命令，真开出一个终端来。
    let knows_the_option = fs::read(&program)
        .ok()?
        .windows(PRINT_ID.len())
        .any(|text| text == PRINT_ID.as_bytes());
    if !knows_the_option {
        return None;
    }
    // 问不出来就照旧交给它起，起不来时那边会报。
    let answer = outside_command(&program)
        .arg(PRINT_ID)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    shown_launcher(std::str::from_utf8(&answer.stdout).ok()?.trim_end())
}

/// 配置只能认出已登记的终端。多个入口共用一个程序时用参数区分。
fn registered_command(program: &str, arguments: &[String]) -> Option<TerminalLauncher> {
    let executable = installed_program(program)?;
    standalone_terminals()
        .into_iter()
        .map(|(_, terminal)| terminal.launcher)
        .find(|launcher| {
            launcher.program_arguments == arguments
                && installed_program(&launcher.program).as_ref() == Some(&executable)
        })
}

/// 命令落到哪个文件。顺着链接走到底：有的系统把默认终端做成一个链接，不走到底认不出是哪个。
fn installed_program(command: &str) -> Option<PathBuf> {
    fs::canonicalize(glib::find_program_in_path(command)?).ok()
}

struct ScannedTerminal {
    desktop_id: String,
    launcher: TerminalLauncher,
}

/// 该显示的终端（`Hidden`、`NoDisplay`、`TryExec` 找不到的、同 ID 被用户目录盖住的 GIO 已经去掉），
/// 按 desktop ID 排序（「自动」最后取第一个，结果要稳定）。
fn standalone_terminals() -> Vec<(DesktopAppInfo, ScannedTerminal)> {
    let mut terminals = gio::AppInfo::all()
        .into_iter()
        .filter(|app| app.should_show())
        .filter_map(|app| {
            let desktop_id = app.id()?.to_string();
            let app = app.downcast::<DesktopAppInfo>().ok()?;
            let launcher = standalone_terminal_launcher(&desktop_id, &app)?;
            Some((
                app,
                ScannedTerminal {
                    desktop_id,
                    launcher,
                },
            ))
        })
        .collect::<Vec<_>>();
    terminals.sort_by(|(_, left), (_, right)| left.desktop_id.cmp(&right.desktop_id));
    terminals
}

fn standalone_terminal_launcher(
    desktop_id: &str,
    app: &DesktopAppInfo,
) -> Option<TerminalLauncher> {
    let is_standalone_terminal = app.categories().is_some_and(|categories| {
        categories
            .split(';')
            .any(|category| category == TERMINAL_CATEGORY)
    }) && !NOT_STANDALONE_TERMINALS.contains(&app_name(desktop_id));
    if !is_standalone_terminal {
        return None;
    }
    let (program, program_arguments) = terminal_exec(&app.string("Exec")?)?;
    let exec_argument = first_declared(app, &EXEC_ARGUMENT_KEYS)
        .or_else(|| {
            UNDECLARED_EXEC_ARGUMENTS
                .iter()
                .find(|(id, _)| *id == desktop_id)
                .map(|(_, argument)| (*argument).to_owned())
        })
        .unwrap_or_else(|| DEFAULT_EXEC_ARGUMENT.to_owned());
    Some(TerminalLauncher {
        application: desktop_id.to_owned(),
        program,
        program_arguments,
        exec_argument: (!exec_argument.is_empty()).then_some(exec_argument),
        directory_argument: first_declared(app, &DIRECTORY_ARGUMENT_KEYS)
            .filter(|argument| !argument.is_empty()),
    })
}

/// 命令切不开就不是能用的入口，仍可选别的终端。
fn terminal_exec(command: &str) -> Option<(String, Vec<String>)> {
    let Ok(arguments) = split_command_line(command) else {
        return None;
    };
    let mut exec = arguments.into_iter().filter_map(without_field_codes);
    Some((exec.next()?, exec.collect()))
}

fn first_declared(app: &DesktopAppInfo, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| app.string(key).map(String::from))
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

/// 一个能起的终端：它自己的命令行，运行命令前要加的参数，指定工作目录的参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TerminalLauncher {
    /// desktop ID；没有 desktop 文件的是命令名。
    pub(crate) application: String,
    program: String,
    program_arguments: Vec<String>,
    exec_argument: Option<String>,
    directory_argument: Option<String>,
}

impl TerminalLauncher {
    /// 在 `directory` 开一个终端。没声明目录参数的终端靠继承工作目录。
    pub(crate) fn directory_command(&self, directory: &Path, token: Option<&str>) -> Command {
        let mut command = self.terminal_command(token);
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

    /// 在终端里运行命令时写在命令前面的部分，`Exec` 的写法。
    pub(crate) fn exec_prefix(&self) -> String {
        std::iter::once(&self.program)
            .chain(&self.program_arguments)
            .chain(&self.exec_argument)
            .map(|argument| command_argument(argument))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(crate) fn running_command(&self, command: &[OsString], token: Option<&str>) -> Command {
        let mut terminal = self.terminal_command(token);
        terminal.args(&self.exec_argument).args(command);
        terminal
    }

    fn terminal_command(&self, token: Option<&str>) -> Command {
        let mut command = Command::from(outside_window_command(&self.program, token));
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
