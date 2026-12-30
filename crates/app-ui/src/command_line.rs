use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::PathBuf;

use desktop_linux::{LocalRequestError, LocalWorkspaceRequest};

use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserPaneLayout, BrowserPaneSession, BrowserSessionSnapshot,
    BrowserTabSession, BrowserViewMode, ColumnBrowserViewport,
};

pub(crate) const HELP_TEXT: &str = "Usage: bennu [OPTIONS] [PATH]...\n\nOpen local directories or reveal local files.\n\nArguments:\n  [PATH]...        Local directories or files to open\n\nOptions:\n      --new-window Open a new window even when Bennu merges launches into an open window\n      --edit       Edit Markdown files, each in a window of its own\n      --select     Select the paths in their folders, folders too, instead of opening them\n      --search TEXT Search all indexed places for TEXT (in the running window if Bennu is open)\n      --box        Open the super box (in the running window if Bennu is open)\n      --show       Bring the window to the front, starting Bennu if it is not running\n      --hide       Close the window (does nothing if Bennu is not running)\n      --toggle     Close the window if it is in front, otherwise bring it to the front\n  -h, --help       Print help\n  -V, --version    Print version\n";
pub(crate) const VERSION_TEXT: &str = concat!("bennu ", env!("CARGO_PKG_VERSION"), "\n");
pub(crate) const RENDERER_PROBE_ARGUMENT: &str = "--renderer-probe";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommandLineAction {
    Launch(ApplicationLaunchRequest),
    /// `--new-window`：不管“启动行为”设置，自己开一个窗口，不交给已经开着的窗口。
    LaunchInNewWindow(ApplicationLaunchRequest),
    ActivationService,
    /// `--file-chooser-service`：别的程序要选文件时弹窗口的后台服务，和主窗口不是一个进程。
    FileChooserService,
    /// `--desktop-search-service`：桌面自己的搜索框来问时，总线起的后台服务，没有窗口。
    DesktopSearchService,
    /// `--search`：在窗口里搜这几个字；Bennu 没开就启动后搜。
    Search(String),
    /// `--edit`：给别的程序的「打开方式」用，只开编辑窗口。
    Edit(Vec<PathBuf>),
    /// `--box`、`--show`、`--hide`、`--toggle`：对开着的 Bennu 说一句话。
    Instance(InstanceCommand),
    RendererProbe,
    PrintHelp,
    PrintVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstanceCommand {
    /// 弹出超级输入框；Bennu 没开就启动后弹出。
    OpenSuperBox,
    /// 窗口到前面；Bennu 没开就启动。不看“启动行为”设置。
    Show,
    /// 关主窗口；Bennu 没开就什么也不做，不为了关它先启动。
    Hide,
    /// 窗口在前台就关，否则呼出；Bennu 没开就启动。
    Toggle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApplicationLaunchRequest {
    ConfiguredStartup,
    ExplicitWorkspace(ExplicitWorkspace),
}

impl ApplicationLaunchRequest {
    pub(crate) fn allows_browser_session_persistence(&self) -> bool {
        matches!(self, Self::ConfiguredStartup)
    }

    pub(crate) fn activation_paths(&self) -> Vec<PathBuf> {
        match self {
            Self::ConfiguredStartup => Vec::new(),
            Self::ExplicitWorkspace(workspace) => workspace.activation_paths.clone(),
        }
    }

    /// `view_mode_of` 说每个文件夹用哪种视图。
    pub(crate) fn explicit_browser_session(
        &self,
        view_mode_of: impl Fn(&BrowserLocation) -> BrowserViewMode,
    ) -> Option<BrowserSessionSnapshot> {
        let Self::ExplicitWorkspace(workspace) = self else {
            return None;
        };
        Some(workspace.browser_session(view_mode_of))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExplicitWorkspace {
    workspace: LocalWorkspaceRequest,
    activation_paths: Vec<PathBuf>,
}

impl ExplicitWorkspace {
    pub(crate) fn from_desktop_workspace(workspace: LocalWorkspaceRequest) -> Self {
        Self {
            workspace,
            activation_paths: Vec::new(),
        }
    }

    pub(crate) fn browser_session(
        &self,
        view_mode_of: impl Fn(&BrowserLocation) -> BrowserViewMode,
    ) -> BrowserSessionSnapshot {
        let tabs = self
            .workspace
            .tabs()
            .iter()
            .enumerate()
            .map(|(id, tab)| (id, tab, BrowserLocation::Directory(tab.directory().into())))
            .map(|(id, tab, location)| BrowserTabSession {
                id,
                view_mode: view_mode_of(&location),
                location,
                selected: tab.selected_paths().first().cloned(),
                selected_paths: tab.selected_paths().iter().cloned().collect(),
                deepest_open_column_directory: None,
                expanded_directories: Vec::new(),
                back_stack: Vec::new(),
                forward_stack: Vec::new(),
            })
            .collect();
        BrowserSessionSnapshot {
            panes: vec![BrowserPaneSession {
                id: BrowserPaneId::PRIMARY,
                tabs,
                active_tab_id: 0,
                column_browser_viewport: ColumnBrowserViewport::default(),
                column_viewports: HashMap::new(),
                list_viewport: None,
            }],
            layout: BrowserPaneLayout::Single {
                active: BrowserPaneId::PRIMARY,
            },
        }
    }
}

#[derive(Debug)]
pub(crate) enum CommandLineError {
    Arguments(String),
    CurrentDirectory(io::Error),
    PathUnavailable { path: PathBuf, source: io::Error },
    UnsupportedPath { path: PathBuf },
    MissingParent { path: PathBuf },
    DirectoryUnreadable { path: PathBuf, source: io::Error },
}

impl fmt::Display for CommandLineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Arguments(message) => write!(formatter, "{message}"),
            Self::CurrentDirectory(error) => {
                write!(
                    formatter,
                    "could not determine the current directory: {error}"
                )
            }
            Self::PathUnavailable { path, source } => {
                write!(formatter, "cannot open '{}': {source}", path.display())
            }
            Self::UnsupportedPath { path } => write!(
                formatter,
                "cannot open '{}': only directories and regular files are supported",
                path.display()
            ),
            Self::MissingParent { path } => {
                write!(
                    formatter,
                    "cannot reveal '{}': no parent directory",
                    path.display()
                )
            }
            Self::DirectoryUnreadable { path, source } => {
                write!(
                    formatter,
                    "cannot read directory '{}': {source}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for CommandLineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::CurrentDirectory(error)
            | Self::PathUnavailable { source: error, .. }
            | Self::DirectoryUnreadable { source: error, .. } => Some(error),
            Self::Arguments(_) | Self::UnsupportedPath { .. } | Self::MissingParent { .. } => None,
        }
    }
}

pub(crate) fn parse_process_arguments() -> Result<CommandLineAction, CommandLineError> {
    parse_arguments(std::env::args_os().skip(1), std::env::current_dir)
}

/// 相对路径才问当前目录：它可能已经删了，那不该拦着打开别的。
pub(crate) fn parse_arguments(
    arguments: impl IntoIterator<Item = OsString>,
    current_directory: impl Fn() -> io::Result<PathBuf>,
) -> Result<CommandLineAction, CommandLineError> {
    use lexopt::Arg::{Long, Short, Value};

    let mut parser = lexopt::Parser::from_args(arguments);
    let mut path_arguments = Vec::new();
    let mut new_window = false;
    let mut select = false;
    let mut edit = false;
    // 只能单独用的那些：不带路径，也不和别的选项一起。
    let mut alone = Vec::new();
    while let Some(argument) = parser
        .next()
        .map_err(|error| CommandLineError::Arguments(error.to_string()))?
    {
        match argument {
            Short('h') | Long("help") => return Ok(CommandLineAction::PrintHelp),
            Short('V') | Long("version") => return Ok(CommandLineAction::PrintVersion),
            Long("new-window") => new_window = true,
            Long("select") => select = true,
            Long("edit") => edit = true,
            Long("activation-service") => {
                alone.push(("--activation-service", CommandLineAction::ActivationService));
            }
            Long("file-chooser-service") => {
                alone.push((
                    "--file-chooser-service",
                    CommandLineAction::FileChooserService,
                ));
            }
            Long("desktop-search-service") => {
                alone.push((
                    "--desktop-search-service",
                    CommandLineAction::DesktopSearchService,
                ));
            }
            Long("search") => {
                let text = parser
                    .value()
                    .and_then(lexopt::ValueExt::string)
                    .map_err(|error| CommandLineError::Arguments(error.to_string()))?;
                alone.push(("--search", CommandLineAction::Search(text)));
            }
            Long("renderer-probe") => {
                alone.push((RENDERER_PROBE_ARGUMENT, CommandLineAction::RendererProbe));
            }
            Long("box") => alone.push((
                "--box",
                CommandLineAction::Instance(InstanceCommand::OpenSuperBox),
            )),
            Long("show") => {
                alone.push(("--show", CommandLineAction::Instance(InstanceCommand::Show)))
            }
            Long("hide") => {
                alone.push(("--hide", CommandLineAction::Instance(InstanceCommand::Hide)))
            }
            Long("toggle") => alone.push((
                "--toggle",
                CommandLineAction::Instance(InstanceCommand::Toggle),
            )),
            Value(path) => path_arguments.push(path),
            unexpected => {
                return Err(CommandLineError::Arguments(
                    unexpected.unexpected().to_string(),
                ));
            }
        }
    }

    let others = alone.len() > 1 || new_window || select || edit || !path_arguments.is_empty();
    if let Some((option, action)) = alone.into_iter().next() {
        return match others {
            true => Err(CommandLineError::Arguments(format!(
                "{option} takes no paths or other options"
            ))),
            false => Ok(action),
        };
    }
    if edit {
        if new_window || select || path_arguments.is_empty() {
            return Err(CommandLineError::Arguments(
                "--edit needs the files to edit and takes no other options".to_owned(),
            ));
        }
        return absolute_paths(path_arguments, current_directory).map(CommandLineAction::Edit);
    }
    if select && path_arguments.is_empty() {
        return Err(CommandLineError::Arguments(
            "--select needs the paths to select".to_owned(),
        ));
    }

    let request = if path_arguments.is_empty() {
        ApplicationLaunchRequest::ConfiguredStartup
    } else {
        // `--select` 是 `FileManager1.ShowItems` 开新窗口时带的：文件夹也在上一级里选中，和交给开着的窗口时一样。
        let classify = match select {
            true => LocalWorkspaceRequest::from_items,
            false => LocalWorkspaceRequest::from_cli_paths,
        };
        ApplicationLaunchRequest::ExplicitWorkspace(classify_explicit_workspace(
            path_arguments,
            current_directory,
            classify,
        )?)
    };
    Ok(if new_window {
        CommandLineAction::LaunchInNewWindow(request)
    } else {
        CommandLineAction::Launch(request)
    })
}

fn classify_explicit_workspace(
    path_arguments: Vec<OsString>,
    current_directory: impl Fn() -> io::Result<PathBuf>,
    classify: fn(Vec<PathBuf>) -> Result<LocalWorkspaceRequest, LocalRequestError>,
) -> Result<ExplicitWorkspace, CommandLineError> {
    let activation_paths = absolute_paths(path_arguments, current_directory)?;
    let workspace =
        classify(activation_paths.clone()).map_err(command_line_error_from_local_request)?;
    Ok(ExplicitWorkspace {
        workspace,
        activation_paths,
    })
}

fn absolute_paths(
    arguments: Vec<OsString>,
    current_directory: impl Fn() -> io::Result<PathBuf>,
) -> Result<Vec<PathBuf>, CommandLineError> {
    let absolute = |argument| {
        let path = PathBuf::from(argument);
        let path = match path.is_absolute() {
            true => path,
            false => current_directory()
                .map_err(CommandLineError::CurrentDirectory)?
                .join(path),
        };
        // 逐段重拼，`bennu .` 的 `.` 不留在地址栏里。
        Ok(path.components().collect())
    };
    arguments.into_iter().map(absolute).collect()
}

fn command_line_error_from_local_request(error: LocalRequestError) -> CommandLineError {
    match error {
        LocalRequestError::PathUnavailable { path, source } => {
            CommandLineError::PathUnavailable { path, source }
        }
        LocalRequestError::UnsupportedPath { path } => CommandLineError::UnsupportedPath { path },
        LocalRequestError::MissingParent { path } => CommandLineError::MissingParent { path },
        LocalRequestError::DirectoryUnreadable { path, source } => {
            CommandLineError::DirectoryUnreadable { path, source }
        }
        other => CommandLineError::Arguments(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;

    use tempfile::TempDir;

    use super::{
        parse_arguments, ApplicationLaunchRequest, CommandLineAction, CommandLineError,
        ExplicitWorkspace, InstanceCommand, HELP_TEXT,
    };
    use crate::model::BrowserLocation;
    use crate::model::{BrowserPaneId, BrowserPaneLayout, BrowserViewMode};

    fn parse(
        arguments: impl IntoIterator<Item = OsString>,
        current_directory: &std::path::Path,
    ) -> Result<CommandLineAction, CommandLineError> {
        parse_arguments(arguments, || Ok(current_directory.to_path_buf()))
    }

    fn explicit_workspace(action: CommandLineAction) -> ExplicitWorkspace {
        let CommandLineAction::Launch(ApplicationLaunchRequest::ExplicitWorkspace(workspace)) =
            action
        else {
            panic!("expected explicit workspace launch");
        };
        workspace
    }

    #[test]
    fn new_window_launches_in_a_window_of_its_own() {
        let root = TempDir::new().expect("create temp directory");

        assert_eq!(
            parse([OsString::from("--new-window")], root.path()).expect("parse new window"),
            CommandLineAction::LaunchInNewWindow(ApplicationLaunchRequest::ConfiguredStartup)
        );
        let with_path = parse(
            [OsString::from("--new-window"), root.path().into()],
            root.path(),
        )
        .expect("parse new window with a path");
        assert!(matches!(
            with_path,
            CommandLineAction::LaunchInNewWindow(ApplicationLaunchRequest::ExplicitWorkspace(_))
        ));
        assert!(parse(
            [
                OsString::from("--new-window"),
                OsString::from("--activation-service")
            ],
            root.path()
        )
        .is_err());
    }

    /// 别的程序要「显示所在位置」、又要开新窗口时：文件夹在上一级里选中，不是打开它。
    #[test]
    fn select_shows_folders_selected_in_their_parent() {
        let root = TempDir::new().expect("create temp directory");
        let folder = root.path().join("photos");
        std::fs::create_dir(&folder).expect("create folder");

        let action = parse(
            [
                OsString::from("--new-window"),
                OsString::from("--select"),
                OsString::from("--"),
                folder.clone().into(),
            ],
            root.path(),
        )
        .expect("parse select");
        let CommandLineAction::LaunchInNewWindow(ApplicationLaunchRequest::ExplicitWorkspace(
            explicit,
        )) = action
        else {
            panic!("expected a new window with paths");
        };
        let tabs = explicit.workspace.tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].directory(), root.path());
        assert_eq!(tabs[0].selected_paths(), [folder]);

        assert!(parse([OsString::from("--select")], root.path()).is_err());
        assert!(parse(
            [OsString::from("--box"), OsString::from("--select")],
            root.path()
        )
        .is_err());
    }

    #[test]
    fn no_arguments_use_configured_startup() {
        let root = TempDir::new().expect("create temp directory");

        let action = parse(Vec::new(), root.path()).expect("parse no arguments");

        assert_eq!(
            action,
            CommandLineAction::Launch(ApplicationLaunchRequest::ConfiguredStartup)
        );
    }

    #[test]
    fn help_and_version_exit_without_launch() {
        let root = TempDir::new().expect("create temp directory");

        assert_eq!(
            parse([OsString::from("--help")], root.path()).expect("parse help"),
            CommandLineAction::PrintHelp
        );
        assert_eq!(
            parse([OsString::from("-h")], root.path()).expect("parse short help"),
            CommandLineAction::PrintHelp
        );
        assert_eq!(
            parse([OsString::from("--version")], root.path()).expect("parse version"),
            CommandLineAction::PrintVersion
        );
        assert_eq!(
            parse([OsString::from("-V")], root.path()).expect("parse short version"),
            CommandLineAction::PrintVersion
        );
    }

    #[test]
    fn unknown_option_is_rejected() {
        let root = TempDir::new().expect("create temp directory");

        let error = parse([OsString::from("--unknown")], root.path())
            .expect_err("unknown option must fail");

        assert!(matches!(error, CommandLineError::Arguments(_)));
    }

    #[test]
    fn directories_and_files_form_ordered_tabs() {
        let root = TempDir::new().expect("create temp directory");
        let first = root.path().join("first");
        let second = root.path().join("second");
        fs::create_dir_all(&first).expect("create first directory");
        fs::create_dir_all(&second).expect("create second directory");
        let first_file = first.join("one.txt");
        let second_file = first.join("two.txt");
        fs::write(&first_file, "one").expect("write first file");
        fs::write(&second_file, "two").expect("write second file");

        let workspace = explicit_workspace(
            parse(
                [
                    first_file.clone().into_os_string(),
                    second.clone().into_os_string(),
                    first.clone().into_os_string(),
                    second_file.clone().into_os_string(),
                ],
                root.path(),
            )
            .expect("parse workspace"),
        );

        assert_eq!(workspace.workspace.tabs().len(), 2);
        assert_eq!(workspace.workspace.tabs()[0].directory(), first);
        assert_eq!(
            workspace.workspace.tabs()[0].selected_paths(),
            &[first_file, second_file]
        );
        assert_eq!(workspace.workspace.tabs()[1].directory(), second);
        assert!(workspace.workspace.tabs()[1].selected_paths().is_empty());
    }

    #[test]
    fn relative_paths_use_supplied_working_directory() {
        let root = TempDir::new().expect("create temp directory");
        let directory = root.path().join("relative");
        fs::create_dir(&directory).expect("create relative directory");

        let workspace = explicit_workspace(
            parse([OsString::from("relative")], root.path()).expect("parse relative directory"),
        );

        assert_eq!(workspace.workspace.tabs()[0].directory(), directory);
    }

    #[test]
    fn invalid_path_rejects_entire_workspace() {
        let root = TempDir::new().expect("create temp directory");
        let valid = root.path().join("valid");
        fs::create_dir(&valid).expect("create valid directory");
        let missing = root.path().join("missing");

        let error = parse(
            [valid.into_os_string(), missing.clone().into_os_string()],
            root.path(),
        )
        .expect_err("one invalid path rejects all paths");

        assert!(matches!(
            error,
            CommandLineError::PathUnavailable { path, .. } if path == missing
        ));
    }

    #[test]
    fn double_dash_accepts_dash_prefixed_path() {
        let root = TempDir::new().expect("create temp directory");
        let directory = root.path().join("-workspace");
        fs::create_dir(&directory).expect("create dash-prefixed directory");

        let workspace = explicit_workspace(
            parse(
                [OsString::from("--"), OsString::from("-workspace")],
                root.path(),
            )
            .expect("parse dash-prefixed path"),
        );

        assert_eq!(workspace.workspace.tabs()[0].directory(), directory);
    }

    #[test]
    fn explicit_workspace_builds_single_pane_session() {
        let root = TempDir::new().expect("create temp directory");
        let directory = root.path().join("workspace");
        fs::create_dir(&directory).expect("create workspace");
        let file = directory.join("selected.txt");
        fs::write(&file, "selected").expect("write selected file");
        let request = match parse([file.clone().into_os_string()], root.path())
            .expect("parse selected file")
        {
            CommandLineAction::Launch(request) => request,
            _ => panic!("expected launch request"),
        };

        for view_mode in [
            BrowserViewMode::List,
            BrowserViewMode::Icons,
            BrowserViewMode::Columns,
        ] {
            let session = request
                .explicit_browser_session(|_| view_mode)
                .expect("build explicit browser session");

            assert_eq!(
                session.layout,
                BrowserPaneLayout::Single {
                    active: BrowserPaneId::PRIMARY
                }
            );
            assert_eq!(session.panes.len(), 1);
            assert_eq!(session.panes[0].active_tab_id, 0);
            assert_eq!(session.panes[0].tabs.len(), 1);
            assert_eq!(
                session.panes[0].tabs[0].location,
                BrowserLocation::Directory(directory.clone())
            );
            assert_eq!(session.panes[0].tabs[0].selected.as_ref(), Some(&file));
            assert!(session.panes[0].tabs[0].selected_paths.contains(&file));
            assert_eq!(session.panes[0].tabs[0].view_mode, view_mode);
        }
    }

    #[test]
    fn symlink_targets_follow_navigation_semantics() {
        use std::os::unix::fs::symlink;

        let root = TempDir::new().expect("create temp directory");
        let directory = root.path().join("directory");
        fs::create_dir(&directory).expect("create directory");
        let file = root.path().join("file.txt");
        fs::write(&file, "file").expect("write file");
        let directory_link = root.path().join("directory-link");
        let file_link = root.path().join("file-link");
        symlink(&directory, &directory_link).expect("link directory");
        symlink(&file, &file_link).expect("link file");

        let workspace = explicit_workspace(
            parse(
                [
                    directory_link.clone().into_os_string(),
                    file_link.clone().into_os_string(),
                ],
                root.path(),
            )
            .expect("parse symlink paths"),
        );

        assert_eq!(workspace.workspace.tabs()[0].directory(), directory_link);
        assert_eq!(workspace.workspace.tabs()[1].directory(), root.path());
        assert_eq!(workspace.workspace.tabs()[1].selected_paths(), &[file_link]);
    }

    #[test]
    fn special_file_is_rejected() {
        use std::os::unix::net::UnixListener;

        let root = TempDir::new().expect("create temp directory");
        let socket = root.path().join("socket");
        let _listener = UnixListener::bind(&socket).expect("bind unix socket");

        let error = parse([socket.clone().into_os_string()], root.path())
            .expect_err("special file must fail");

        assert!(matches!(
            error,
            CommandLineError::UnsupportedPath { path } if path == socket
        ));
    }

    #[test]
    fn non_utf8_paths_are_preserved() {
        use std::os::unix::ffi::OsStringExt;

        let root = TempDir::new().expect("create temp directory");
        let name = OsString::from_vec(vec![b'w', b'o', b'r', b'k', 0xff]);
        let directory = root.path().join(&name);
        fs::create_dir(&directory).expect("create non-UTF-8 directory");
        let file_name = OsString::from_vec(vec![b'f', b'i', b'l', b'e', 0xfe]);
        let file = directory.join(&file_name);
        fs::write(&file, "file").expect("write non-UTF-8 file");

        let workspace = explicit_workspace(
            parse([file.clone().into_os_string()], root.path()).expect("parse non-UTF-8 file"),
        );

        assert_eq!(workspace.workspace.tabs()[0].directory(), directory);
        assert_eq!(workspace.workspace.tabs()[0].selected_paths(), &[file]);
    }

    #[test]
    fn a_deleted_current_directory_only_stops_relative_paths() {
        let root = TempDir::new().expect("create temp directory");
        let gone = || Err(std::io::ErrorKind::NotFound.into());

        assert!(parse_arguments([], gone).is_ok());
        assert!(parse_arguments([root.path().into()], gone).is_ok());
        assert!(matches!(
            parse_arguments([OsString::from(".")], gone),
            Err(CommandLineError::CurrentDirectory(_))
        ));
    }

    /// 比字，不比路径：`/a/.` 和 `/a` 当路径比是一样的，写在地址栏里不一样。`..` 照留着，前面可能是符号链接。
    #[test]
    fn a_dot_does_not_stay_in_the_opened_path() {
        let here = std::path::Path::new("/notes");
        for (typed, opened) in [
            (".", "/notes"),
            ("./a.md", "/notes/a.md"),
            ("/b/./c.md", "/b/c.md"),
            ("../d.md", "/notes/../d.md"),
        ] {
            let parsed = parse(["--edit", typed].map(OsString::from), here).unwrap();
            let CommandLineAction::Edit(paths) = parsed else {
                panic!("expected files to edit");
            };
            assert_eq!(paths[0].as_os_str(), opened);
        }
    }

    #[test]
    fn editing_takes_files_and_nothing_else() {
        let here = std::path::Path::new("/notes");
        let edit = |arguments: &[&str]| parse(arguments.iter().map(OsString::from), here);
        assert_eq!(
            edit(&["--edit", "a.md", "/b.md"]).unwrap(),
            CommandLineAction::Edit(vec!["/notes/a.md".into(), "/b.md".into()])
        );
        assert!(edit(&["--edit"]).is_err());
        for other in ["--new-window", "--select", "--show"] {
            assert!(edit(&["--edit", "a.md", other]).is_err(), "{other}");
        }
    }

    /// 给后台、给开着的窗口的那些选项：单独用才认，带了路径、别的选项都报错，不挑一个来做。
    #[test]
    fn options_that_stand_alone_take_nothing_else() {
        let here = std::path::Path::new("/");
        let alone = [
            (
                "--box",
                CommandLineAction::Instance(InstanceCommand::OpenSuperBox),
            ),
            ("--show", CommandLineAction::Instance(InstanceCommand::Show)),
            ("--hide", CommandLineAction::Instance(InstanceCommand::Hide)),
            (
                "--toggle",
                CommandLineAction::Instance(InstanceCommand::Toggle),
            ),
            ("--activation-service", CommandLineAction::ActivationService),
            (
                "--file-chooser-service",
                CommandLineAction::FileChooserService,
            ),
            ("--renderer-probe", CommandLineAction::RendererProbe),
        ];
        for (flag, action) in &alone {
            assert_eq!(&parse([OsString::from(flag)], here).unwrap(), action);
            let others = alone.iter().map(|(other, _)| *other);
            for extra in others.chain(["--new-window", "--select", "/tmp"]) {
                assert!(
                    parse([OsString::from(flag), OsString::from(extra)], here).is_err(),
                    "{flag} {extra}"
                );
            }
        }
    }

    #[test]
    fn help_lists_what_people_type_and_not_what_services_pass() {
        for flag in ["--box", "--show", "--hide", "--toggle", "--edit"] {
            assert!(HELP_TEXT.contains(flag), "{flag}");
        }
        for flag in [
            "--activation-service",
            "--file-chooser-service",
            "--renderer-probe",
        ] {
            assert!(!HELP_TEXT.contains(flag), "{flag}");
        }
    }
}
