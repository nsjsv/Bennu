//! 程序和文件类型的关联：哪些程序能打开某种类型、默认是哪个、设默认、把文件交给程序。规则（各层
//! mimeapps.list、桌面专属列表、父类型、`TryExec`/`Hidden`/`OnlyShowIn`）全交给 GIO，和系统里别的
//! 程序看到的一样。文件类型由调用方给：全程序只有一个判类型的地方，图标、属性和这里对得上。
//! 都在 GIO 线程上做，跨线程只带名字和 desktop ID。

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use bennu_subprocess::outside_environment;
use gio::glib;
use gio::prelude::*;
use gio_unix::prelude::*;
use gio_unix::DesktopAppInfo;

use crate::command_line::split_command_line;
use crate::desktop_file::DesktopFile;
use crate::gio_runtime::run_on_gio_thread;
use crate::icon_theme::IconTheme;
use crate::open::OpenError;
use crate::program_scope::in_own_scopes;
use crate::terminal_emulators::{terminal_launcher_now, TerminalChoice};

const DESKTOP_ENTRY: &str = "Desktop Entry";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Application {
    pub desktop_id: String,
    pub name: String,
    pub icon: Option<ApplicationIcon>,
}

/// 程序的图标：主题里的名字（GIO 已去掉旧写法带的 `.png` 这类后缀），或者直接给的文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplicationIcon {
    Named(String),
    File(PathBuf),
}

/// 能打开某种类型的程序；同一个程序只出现在最前面的那一组。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypeApplications {
    pub default: Option<Application>,
    /// 声明了这种类型的。
    pub recommended: Vec<Application>,
    /// 只声明了它的父类型的（例如 markdown 的纯文本编辑器）。
    pub related: Vec<Application>,
}

/// 用什么打开。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplicationLaunch {
    /// 装了的程序的 desktop ID。
    Installed(String),
    /// 用户输入的命令：按 `Exec` 的规则切参数、展开 `%f` 这类字段码，没写文件字段码时文件加在
    /// 最后；不经 shell。
    Command {
        command_line: String,
        host: CommandHost,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandHost {
    Direct,
    /// 在设置里选的终端里跑。
    Terminal,
}

/// `languages` 是程序名的本地化标签，先具体后笼统。
pub async fn applications_for_type(
    mime_type: String,
    languages: &'static [&'static str],
) -> Result<TypeApplications, OpenError> {
    let applications = run_on_gio_thread(move |_| async move {
        let mut listed = HashSet::new();
        let mut unlisted = |apps: Vec<gio::AppInfo>| {
            apps.into_iter()
                .filter(opens_files)
                .filter_map(|app| application(&app, languages))
                .filter(|application| listed.insert(application.desktop_id.clone()))
                .collect::<Vec<_>>()
        };
        let default = unlisted(
            gio::AppInfo::default_for_type(&mime_type, false)
                .into_iter()
                .collect(),
        )
        .pop();
        let recommended = unlisted(gio::AppInfo::recommended_for_type(&mime_type));
        let related = unlisted(gio::AppInfo::fallback_for_type(&mime_type));
        TypeApplications {
            default,
            recommended,
            related,
        }
    })
    .await?;
    Ok(applications)
}

/// 系统里所有该显示、能接文件的程序，按名字排好。
pub async fn other_applications(
    languages: &'static [&'static str],
) -> Result<Vec<Application>, OpenError> {
    shown_applications(languages, opens_files).await
}

/// 系统里所有该显示的程序，按名字排好。
pub async fn installed_applications(
    languages: &'static [&'static str],
) -> Result<Vec<Application>, OpenError> {
    shown_applications(languages, |_| true).await
}

async fn shown_applications(
    languages: &'static [&'static str],
    wanted: fn(&gio::AppInfo) -> bool,
) -> Result<Vec<Application>, OpenError> {
    let applications = run_on_gio_thread(move |_| async move {
        let mut applications = gio::AppInfo::all()
            .into_iter()
            .filter(|app| app.should_show() && wanted(app))
            .filter_map(|app| application(&app, languages))
            .collect::<Vec<_>>();
        applications.sort_by_cached_key(|application| application.name.to_lowercase());
        applications
    })
    .await?;
    Ok(applications)
}

/// `mime_type` 的默认程序；没有为 None。
pub async fn default_application(
    mime_type: String,
    languages: &'static [&'static str],
) -> Result<Option<Application>, OpenError> {
    let application = run_on_gio_thread(move |_| async move {
        gio::AppInfo::default_for_type(&mime_type, false)
            .and_then(|app| application(&app, languages))
    })
    .await?;
    Ok(application)
}

/// 用 `mime_type` 的默认程序打开 `path`。
pub async fn open_path(
    path: impl AsRef<Path>,
    mime_type: &str,
    terminal: &TerminalChoice,
) -> Result<(), OpenError> {
    let path = path.as_ref().to_path_buf();
    let mime_type = mime_type.to_owned();
    let terminal = terminal.clone();
    run_on_gio_thread(move |_| async move {
        let app = gio::AppInfo::default_for_type(&mime_type, false)
            .and_then(|app| app.downcast::<DesktopAppInfo>().ok())
            .ok_or_else(|| OpenError::NoDefaultApplication {
                path: path.clone(),
                mime_type,
            })?;
        Program::Installed(app).start(&[path], &terminal)
    })
    .await?
}

/// 交给同一个默认程序的一组文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultOpening {
    pub desktop_id: String,
    pub paths: Vec<PathBuf>,
    /// 会开几个窗口：程序一次只收一个文件时 GIO 每个文件起一个进程。
    pub windows: usize,
}

/// 一批文件按各自类型的默认程序分好的组：同一个程序的文件一次交给它（看图程序一个窗口里
/// 翻全部图片，而不是一张图一个窗口）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DefaultOpenings {
    pub by_application: Vec<DefaultOpening>,
    /// 类型没有默认程序的。
    pub without_default: Vec<PathBuf>,
}

impl DefaultOpenings {
    pub fn windows(&self) -> usize {
        self.by_application
            .iter()
            .map(|opening| opening.windows)
            .sum()
    }
}

/// `files` 是路径和它的类型。
pub async fn default_openings(files: Vec<(PathBuf, String)>) -> Result<DefaultOpenings, OpenError> {
    let openings = run_on_gio_thread(move |_| async move {
        // 类型 → 默认程序和它是不是一个文件一个进程；同类型的文件只问一次。
        let mut defaults = HashMap::<String, Option<(String, bool)>>::new();
        let mut openings = DefaultOpenings::default();
        for (path, mime_type) in files {
            let default = defaults.entry(mime_type).or_insert_with_key(|mime_type| {
                let app = gio::AppInfo::default_for_type(mime_type, false)?;
                let one_per_file = app
                    .commandline()
                    .is_some_and(|exec| one_file_per_process(&exec.to_string_lossy()));
                Some((app.id()?.into(), one_per_file))
            });
            let Some((desktop_id, one_per_file)) = default.clone() else {
                openings.without_default.push(path);
                continue;
            };
            match openings
                .by_application
                .iter_mut()
                .find(|opening| opening.desktop_id == desktop_id)
            {
                Some(opening) => {
                    opening.paths.push(path);
                    opening.windows += usize::from(one_per_file);
                }
                None => openings.by_application.push(DefaultOpening {
                    desktop_id,
                    paths: vec![path],
                    windows: 1,
                }),
            }
        }
        openings
    })
    .await?;
    Ok(openings)
}

/// 用 `launch` 打开 `paths`。`default_for` 有值时先把它设为这种类型的默认程序（命令由 GIO 存成
/// `userapp-*.desktop`）；设默认失败照样打开，打开成功后再报 `DefaultNotSaved`。
pub async fn open_paths_with(
    paths: Vec<PathBuf>,
    launch: ApplicationLaunch,
    default_for: Option<String>,
    terminal: &TerminalChoice,
) -> Result<(), OpenError> {
    let terminal = terminal.clone();
    run_on_gio_thread(move |_| async move {
        let (program, default_not_saved) = match default_for {
            Some(mime_type) => Program::saved_as_default(launch, &mime_type)?,
            None => (Program::of(launch)?, None),
        };
        program.start(&paths, &terminal)?;
        default_not_saved.map_or(Ok(()), Err)
    })
    .await?
}

enum Program {
    Installed(DesktopAppInfo),
    Command {
        command_line: String,
        host: CommandHost,
    },
}

impl Program {
    fn of(launch: ApplicationLaunch) -> Result<Self, OpenError> {
        Ok(match launch {
            ApplicationLaunch::Installed(desktop_id) => Self::Installed(installed(&desktop_id)?),
            ApplicationLaunch::Command { command_line, host } => {
                Self::Command { command_line, host }
            }
        })
    }

    /// 设默认之后的命令已经是 GIO 存下的程序文件，和装了的程序一样起（要终端的套上选的终端）。
    fn saved_as_default(
        launch: ApplicationLaunch,
        mime_type: &str,
    ) -> Result<(Self, Option<OpenError>), OpenError> {
        let app = match &launch {
            ApplicationLaunch::Installed(desktop_id) => installed(desktop_id)?,
            ApplicationLaunch::Command { command_line, host } => {
                let flags = match host {
                    CommandHost::Direct => gio::AppInfoCreateFlags::NONE,
                    CommandHost::Terminal => gio::AppInfoCreateFlags::NEEDS_TERMINAL,
                };
                command_program(command_line, flags)?
            }
        };
        let Err(error) = app.set_as_default_for_type(mime_type) else {
            // 命令刚被存成文件，内存里的这份没有键（问 `Terminal` 会出错）：从文件重新读。
            let saved = app
                .filename()
                .and_then(DesktopAppInfo::from_filename)
                .unwrap_or(app);
            return Ok((Self::Installed(saved), None));
        };
        let not_saved = OpenError::DefaultNotSaved {
            application: app.name().into(),
            mime_type: mime_type.to_owned(),
            reason: error.message().to_owned(),
        };
        let program = match launch {
            ApplicationLaunch::Installed(_) => Self::Installed(app),
            ApplicationLaunch::Command { command_line, host } => {
                Self::Command { command_line, host }
            }
        };
        Ok((program, Some(not_saved)))
    }

    fn start(self, paths: &[PathBuf], terminal: &TerminalChoice) -> Result<(), OpenError> {
        let app = match self {
            Self::Installed(app) if app.boolean("Terminal") => {
                let hosted = in_terminal(&app, &terminal_prefix(app.name().as_str(), terminal)?)?;
                return launch(&hosted, &application_id(&app), paths);
            }
            Self::Installed(app) => app,
            Self::Command {
                command_line,
                host: CommandHost::Direct,
            } => command_program(&command_line, gio::AppInfoCreateFlags::NONE)?,
            Self::Command {
                command_line,
                host: CommandHost::Terminal,
            } => {
                let prefix = terminal_prefix(&command_line, terminal)?;
                command_program(
                    &format!("{prefix} {command_line}"),
                    gio::AppInfoCreateFlags::NONE,
                )?
            }
        };
        launch(&app, &application_id(&app), paths)
    }
}

/// 系统里认这个程序的名字；用户输入的命令没有 desktop ID，用程序名。
pub(crate) fn application_id(app: &DesktopAppInfo) -> String {
    app.id().unwrap_or_else(|| app.name()).into()
}

fn installed(desktop_id: &str) -> Result<DesktopAppInfo, OpenError> {
    DesktopAppInfo::new(desktop_id).ok_or_else(|| OpenError::ApplicationUnavailable {
        desktop_id: desktop_id.to_owned(),
    })
}

/// 用户输入的命令做成的程序（`Exec` 写法，不经 shell）。没写文件字段码（`%f` `%F` `%u` `%U`）时
/// 文件一次全加在最后（`%F`），写了就照它写的。不用 GIO 的 `create_from_commandline`：它不管写没写
/// 都再补一个 `%f`，没写时选几个文件就起几个进程、在终端里跑就开几个终端窗口（2026-12-07 B-020），
/// 写了 `%f` 时又变成一个进程拿两个文件。
fn command_program(
    command_line: &str,
    flags: gio::AppInfoCreateFlags,
) -> Result<DesktopAppInfo, OpenError> {
    let invalid = |reason: String| OpenError::InvalidCommand {
        command_line: command_line.to_owned(),
        reason,
    };
    let arguments = split_command_line(command_line).map_err(|error| invalid(error.to_string()))?;
    let program = arguments
        .first()
        .ok_or_else(|| invalid("the command is empty".to_owned()))?;
    let exec = if takes_files(command_line) {
        command_line.to_owned()
    } else {
        format!("{command_line} %F")
    };
    let key_file = glib::KeyFile::new();
    key_file.set_string(DESKTOP_ENTRY, "Type", "Application");
    // 和 GIO 给命令起的名字一样取程序的文件名：设成默认后打开方式里显示的就是它。
    let name = Path::new(program).file_name().map_or_else(
        || program.clone(),
        |name| name.to_string_lossy().into_owned(),
    );
    key_file.set_string(DESKTOP_ENTRY, "Name", &name);
    key_file.set_string(DESKTOP_ENTRY, "Exec", &exec);
    key_file.set_boolean(DESKTOP_ENTRY, "NoDisplay", true);
    if flags.contains(gio::AppInfoCreateFlags::NEEDS_TERMINAL) {
        key_file.set_boolean(DESKTOP_ENTRY, "Terminal", true);
    }
    // GLib 认不出 `Exec` 的程序（不在 PATH 里、没有执行权限）时不给建程序。
    DesktopAppInfo::from_keyfile(&key_file)
        .ok_or_else(|| invalid(format!("{program} was not found")))
}

/// `Exec` 里接文件的字段码（`f` `F` `u` `U`）；`%%` 是字面的 `%`。
fn file_field_codes(command_line: &str) -> impl Iterator<Item = char> + '_ {
    let mut characters = command_line.chars();
    std::iter::from_fn(move || {
        while let Some(character) = characters.next() {
            // 每个 `%` 连着后面一个字是一个码：`%%f` 是字面的 `%` 加 `f`。
            if character == '%' {
                if let Some(code @ ('f' | 'F' | 'u' | 'U')) = characters.next() {
                    return Some(code);
                }
            }
        }
        None
    })
}

fn takes_files(command_line: &str) -> bool {
    file_field_codes(command_line).next().is_some()
}

/// 只有单数的文件字段码（`%f` `%u`）：GIO 每个文件起一个进程。
fn one_file_per_process(exec: &str) -> bool {
    let codes = file_field_codes(exec).collect::<Vec<_>>();
    codes.iter().any(char::is_ascii_lowercase) && !codes.iter().any(char::is_ascii_uppercase)
}

/// 选的终端里运行命令的前缀（`Exec` 写法）；找不到能用的终端时报给 `application`。
fn terminal_prefix(application: &str, terminal: &TerminalChoice) -> Result<String, OpenError> {
    terminal_launcher_now(terminal)
        .map(|launcher| launcher.exec_prefix())
        .ok_or_else(|| OpenError::TerminalUnavailable {
            application: application.to_owned(),
            terminal: terminal.clone(),
        })
}

/// `Terminal=true` 的程序：照它的 desktop 文件起，只在 `Exec` 前面套上选的终端（GIO 自己挑终端时
/// 只认一份写死的名单）。`Path=`、`%c` 这些照旧由 GIO 处理。
fn in_terminal(app: &DesktopAppInfo, prefix: &str) -> Result<DesktopAppInfo, OpenError> {
    let not_started = |reason: String| OpenError::Launch {
        application: app.name().into(),
        reason,
    };
    let filename = app
        .filename()
        .ok_or_else(|| not_started("the program has no desktop file".to_owned()))?;
    let key_file = glib::KeyFile::new();
    key_file
        .load_from_file(&filename, glib::KeyFileFlags::KEEP_TRANSLATIONS)
        .map_err(|error| not_started(error.message().to_owned()))?;
    let exec = key_file
        .string(DESKTOP_ENTRY, "Exec")
        .map_err(|error| not_started(error.message().to_owned()))?;
    key_file.set_string(DESKTOP_ENTRY, "Exec", &format!("{prefix} {exec}"));
    key_file.set_boolean(DESKTOP_ENTRY, "Terminal", false);
    DesktopAppInfo::from_keyfile(&key_file)
        .ok_or_else(|| not_started("the program's desktop file is not usable".to_owned()))
}

/// GIO 起程序时用的环境（见 [`outside_environment`]）。
fn launch_context() -> gio::AppLaunchContext {
    let context = gio::AppLaunchContext::new();
    for (name, value) in outside_environment() {
        match value {
            Some(value) => context.setenv(name, value),
            None => context.unsetenv(name),
        }
    }
    context
}

/// 起的程序和 Bennu 所在的终端断开标准输入输出：vim 这类程序不能抢走启动 Bennu 的那个终端。起几个进程就分几组，
/// 都算在 `application_id` 名下。
pub(crate) fn launch(
    app: &DesktopAppInfo,
    application_id: &str,
    paths: &[PathBuf],
) -> Result<(), OpenError> {
    let not_started = |reason: String| OpenError::Launch {
        application: app.name().into(),
        reason,
    };
    let uris = paths
        .iter()
        .map(|path| gio::File::for_path(path).uri())
        .collect::<Vec<_>>();
    let uris = uris.iter().map(|uri| uri.as_str()).collect::<Vec<_>>();
    let input = File::open("/dev/null").map_err(|error| not_started(error.to_string()))?;
    let output = OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .map_err(|error| not_started(error.to_string()))?;
    in_own_scopes(application_id, &[], |gate| {
        app.launch_uris_as_manager_with_fds(
            &uris,
            Some(&launch_context()),
            glib::SpawnFlags::SEARCH_PATH,
            Some(Box::new(move || gate.pass())),
            None,
            Some(&input),
            Some(&output),
            Some(&output),
        )
    })
    .map_err(|error| not_started(error.to_string()))?
    .map_err(|error| not_started(error.message().to_owned()))
}

/// 把一个参数写进 `ApplicationLaunch::Command` 的命令里（`Exec` 的写法）：按需加引号，字面的 `%`
/// 写成 `%%`（GIO 先展开字段码再切参数）。
pub fn command_argument(argument: &str) -> String {
    let escaped = argument.replace('%', "%%");
    let plain = !escaped.is_empty()
        && escaped
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-./=:@%+,".contains(&byte));
    if plain {
        escaped
    } else {
        glib::shell_quote(&escaped).to_string_lossy().into_owned()
    }
}

/// 打开方式只列能接文件或网址的程序。
fn opens_files(app: &gio::AppInfo) -> bool {
    app.supports_files() || app.supports_uris()
}

fn application(app: &gio::AppInfo, languages: &[&str]) -> Option<Application> {
    Some(Application {
        desktop_id: app.id()?.into(),
        name: application_name(app, languages),
        icon: app.icon().and_then(|icon| application_icon(&icon)),
    })
}

fn application_icon(icon: &gio::Icon) -> Option<ApplicationIcon> {
    if let Some(themed) = icon.downcast_ref::<gio::ThemedIcon>() {
        return themed
            .names()
            .first()
            .map(|name| ApplicationIcon::Named(name.to_string()));
    }
    icon.downcast_ref::<gio::FileIcon>()?
        .file()
        .path()
        .map(ApplicationIcon::File)
}

/// 图标文件：名字在用户选的 `theme` 里找最接近 `size` 像素的，找不到为 None。要读盘，在阻塞线程上调。
pub fn application_icon_file(
    icon: &ApplicationIcon,
    theme: &IconTheme,
    size: u16,
) -> Option<PathBuf> {
    match icon {
        ApplicationIcon::File(path) => Some(path.clone()),
        ApplicationIcon::Named(name) => theme.application_file(name, size),
    }
}

/// 界面语言可以和进程的语言不一样：按 `languages` 读 `Name[语言]`，读不到用 GIO 给的名字。
pub(crate) fn application_name(app: &gio::AppInfo, languages: &[&str]) -> String {
    languages
        .first()
        .and_then(|language| {
            let filename = app.downcast_ref::<DesktopAppInfo>()?.filename()?;
            let text = std::fs::read_to_string(filename).ok()?;
            DesktopFile::parse(&text)
                .ok()?
                .localized(DESKTOP_ENTRY, "Name", Some(language))
        })
        .unwrap_or_else(|| app.name().into())
}

#[cfg(test)]
#[path = "applications_tests.rs"]
mod tests;
