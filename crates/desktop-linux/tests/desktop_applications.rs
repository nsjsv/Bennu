//! 程序关联、打开、终端，对着一套临时的 XDG 目录跑，不碰用户桌面。GIO 第一次用时就记下 XDG 目录：
//! 每个测试先等同一份 `fixture` 设好环境再碰 GIO。程序和终端都是临时目录里的脚本，把收到的参数和
//! 标准输入输出指向哪写进记录文件；测试共用这些记录，一个一个跑。

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use desktop_linux::{
    application_icon_file, applications_for_type, default_application, default_openings,
    installed_terminals, open_path, open_paths_with, other_applications, ApplicationIcon,
    ApplicationLaunch, CommandHost, DefaultOpening, IconTheme, LaunchContext, OpenError,
    TerminalChoice,
};
use tokio::sync::{Mutex, MutexGuard};

const MARKDOWN: &str = "text/markdown";
const RECORD_TIMEOUT: Duration = Duration::from_secs(10);

static FIXTURE: LazyLock<Fixture> = LazyLock::new(Fixture::create);
static ONE_AT_A_TIME: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

async fn fixture() -> (&'static Fixture, MutexGuard<'static, ()>) {
    let fixture = LazyLock::force(&FIXTURE);
    (fixture, ONE_AT_A_TIME.lock().await)
}

struct Fixture {
    bin: PathBuf,
    records: PathBuf,
    icons: PathBuf,
    documents: PathBuf,
    data_home: PathBuf,
    config_home: PathBuf,
}

impl Fixture {
    fn create() -> Self {
        // 测试自己的临时目录，每次运行先清空。
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("desktop_applications");
        if root.exists() {
            fs::remove_dir_all(&root).expect("clear the previous run");
        }
        let path = |relative: &str| {
            let path = root.join(relative);
            fs::create_dir_all(&path).expect("create fixture directory");
            path
        };
        let data_system = path("data-system");
        // 父类型（markdown 是一种纯文本）要读系统的类型库。
        std::os::unix::fs::symlink("/usr/share/mime", data_system.join("mime"))
            .expect("link the system MIME database");
        std::env::set_var("XDG_DATA_DIRS", &data_system);
        std::env::set_var("XDG_CONFIG_DIRS", path("config-system"));
        std::env::set_var("XDG_CURRENT_DESKTOP", "BennuTest");
        // 图标主题还看 `~/.icons`。
        std::env::set_var("HOME", path("home"));
        let fixture = Self {
            bin: path("bin"),
            records: path("records"),
            icons: data_system.join("icons"),
            documents: path("documents"),
            data_home: path("data-home"),
            config_home: path("config-home"),
        };
        std::env::set_var("XDG_DATA_HOME", &fixture.data_home);
        std::env::set_var("XDG_CONFIG_HOME", &fixture.config_home);

        for program in ["viewer", "editor", "console-app", "term", "user-term"] {
            fixture.recorder(program);
        }
        let system = data_system.join("applications");
        let user = fixture.data_home.join("applications");
        let bin = fixture.bin.display().to_string();
        let entries = [
            (&system, "bennu-viewer.desktop", format!("Name=Viewer\nName[zh_CN]=查看器\nIcon=bennu-viewer\nExec={bin}/viewer %F\nMimeType=text/markdown;\n")),
            (&system, "bennu-reader.desktop", format!("Name=Reader\nIcon={}\nExec={bin}/viewer --reader %U\nMimeType=text/markdown;\n", fixture.reader_icon().display())),
            (&system, "bennu-markdown-menuless.desktop", format!("Name=Menuless Markdown\nNoDisplay=true\nExec={bin}/viewer %F\nMimeType=text/markdown;\n")),
            (&system, "bennu-no-files.desktop", format!("Name=No Files\nExec={bin}/viewer\nMimeType=text/markdown;\n")),
            (&system, "bennu-editor.desktop", format!("Name=Editor\nIcon=bennu-editor.svg\nExec={bin}/editor %F\nMimeType=text/plain;\n")),
            (&system, "bennu-other.desktop", format!("Name=Other\nExec={bin}/viewer %U\n")),
            // 一次收全部文件的、一次只收一个的（GIO 每个文件起一个进程）。
            (&system, "bennu-gallery.desktop", format!("Name=Gallery\nNoDisplay=true\nExec={bin}/viewer %U\nMimeType=application/x-bennu-picture;\n")),
            (&system, "bennu-single.desktop", format!("Name=Single\nNoDisplay=true\nExec={bin}/viewer %f\nMimeType=application/x-bennu-single;\n")),
            (&system, "bennu-console-app.desktop", format!("Name=Console App\nTerminal=true\nExec={bin}/console-app --flag %F\nMimeType=application/x-bennu-console;\n")),
            (&system, "bennu-term.desktop", format!("Name=Bennu Term\nName[zh_CN]=终端\nExec={bin}/term\nCategories=System;TerminalEmulator;\nX-TerminalArgExec=-x\n")),
            (&system, "bennu-hidden-term.desktop", format!("Name=Hidden\nHidden=true\nExec={bin}/term\nCategories=TerminalEmulator;\n")),
            (&system, "bennu-menuless-term.desktop", format!("Name=Menuless\nNoDisplay=true\nExec={bin}/term\nCategories=TerminalEmulator;\n")),
            (&system, "bennu-missing-term.desktop", "Name=Missing\nTryExec=/nonexistent/bennu-test-terminal\nExec=missing\nCategories=TerminalEmulator;\n".to_owned()),
            (&system, "kitty-open.desktop", format!("Name=Open In Kitty\nExec={bin}/term +open %U\nCategories=TerminalEmulator;\n")),
            (&system, "bennu-overridden-term.desktop", format!("Name=Overridden\nExec={bin}/term\nCategories=TerminalEmulator;\n")),
            (&user, "bennu-overridden-term.desktop", format!("Name=Overridden\nHidden=true\nExec={bin}/term\nCategories=TerminalEmulator;\n")),
            (&user, "bennu-user-term.desktop", format!("Name=User Term\nExec={bin}/user-term --new\nCategories=TerminalEmulator;\n")),
            // 改了 desktop ID 的终端（设置里存的是旧的 `renamed-term.desktop`），和反向域名命名的后台服务。
            (&system, "org.bennu.renamed-term.desktop", format!("Name=Renamed Term\nExec={bin}/term --renamed\nCategories=TerminalEmulator;\nX-TerminalArgExec=-x\n")),
            (&system, "org.codeberg.dnkl.foot-server.desktop", format!("Name=Foot Server\nExec={bin}/term --server\nCategories=System;TerminalEmulator;\n")),
        ];
        // 类型到程序的对应 GIO 从 mimeinfo.cache 读（装程序时 update-desktop-database 写的）。
        let mut declared_types = BTreeMap::<String, Vec<&str>>::new();
        for (directory, desktop_id, body) in &entries {
            fs::create_dir_all(directory).expect("create applications directory");
            fs::write(
                directory.join(desktop_id),
                format!("[Desktop Entry]\nType=Application\n{body}"),
            )
            .expect("write desktop entry");
            let declared = body.lines().find_map(|line| line.strip_prefix("MimeType="));
            for mime_type in declared
                .into_iter()
                .flat_map(|types| types.split_terminator(';'))
            {
                declared_types
                    .entry(mime_type.to_owned())
                    .or_default()
                    .push(desktop_id);
            }
        }
        let mime_cache = declared_types
            .iter()
            .map(|(mime_type, desktop_ids)| format!("{mime_type}={};\n", desktop_ids.join(";")))
            .collect::<String>();
        fs::write(
            system.join("mimeinfo.cache"),
            format!("[MIME Cache]\n{mime_cache}"),
        )
        .expect("write mimeinfo.cache");
        // hicolor 有两个图标；另一个主题只盖住其中一个，其余从 hicolor 继承。
        let theme_files = [
            ("hicolor/index.theme", "[Icon Theme]\nName=Hicolor\nDirectories=48x48/apps,scalable/apps\n\n[48x48/apps]\nSize=48\nType=Fixed\n\n[scalable/apps]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n"),
            ("hicolor/48x48/apps/bennu-viewer.png", ""),
            ("hicolor/scalable/apps/bennu-editor.svg", ""),
            ("BennuTheme/index.theme", "[Icon Theme]\nName=Bennu Theme\nInherits=hicolor\nDirectories=48x48/apps\n\n[48x48/apps]\nSize=48\nType=Fixed\n"),
            ("BennuTheme/48x48/apps/bennu-viewer.png", ""),
        ];
        for (relative, text) in theme_files {
            let file = fixture.icons.join(relative);
            fs::create_dir_all(file.parent().unwrap()).expect("create icon directory");
            fs::write(file, text).expect("write icon theme file");
        }
        fs::write(fixture.reader_icon(), "").expect("write reader icon");
        fs::write(
            fixture.config_home.join("mimeapps.list"),
            "[Default Applications]\ntext/markdown=bennu-viewer.desktop\n\
             x-scheme-handler/terminal=bennu-user-term.desktop\n",
        )
        .expect("write mimeapps.list");
        fixture
    }

    /// 假程序：参数一行一个，然后 `--stdio--`，然后标准输入、输出、错误各指向哪。
    /// 先读出指向再写记录：dash 给外部命令做 `>&3` 重定向时会先改自己的 fd 1，`readlink ... >&3` 读到的是
    /// 记录文件。
    fn recorder(&self, program: &str) {
        let path = self.bin.join(program);
        let record = self.records.join(program);
        fs::write(
            &path,
            format!(
                "#!/bin/sh\nexec 3> '{0}.part'\nprintf '%s\\n' \"$@\" >&3\necho --stdio-- >&3\n\
                 for fd in 0 1 2; do target=$(readlink /proc/$$/fd/$fd); echo \"$target\" >&3; done\n\
                 exec 3>&-\nmv '{0}.part' '{0}'\n",
                record.display()
            ),
        )
        .expect("write fake program");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("make executable");
    }

    fn reader_icon(&self) -> PathBuf {
        self.documents.join("reader-icon.png")
    }

    fn document(&self, name: &str) -> PathBuf {
        let path = self.documents.join(name);
        fs::write(&path, "# title\n").expect("write document");
        path
    }

    fn program(&self, program: &str) -> String {
        self.bin.join(program).display().to_string()
    }

    /// 等 `program` 被起来并写完记录，取它收到的参数和标准输入输出；取完删掉，下一项重新等。
    async fn record_of(&self, program: &str) -> (Vec<String>, Vec<String>) {
        let path = self.records.join(program);
        let started = Instant::now();
        while !path.exists() {
            assert!(
                started.elapsed() < RECORD_TIMEOUT,
                "{program} was not started"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let text = fs::read_to_string(&path).expect("read record");
        fs::remove_file(&path).expect("remove record");
        let mut lines = text.lines().map(str::to_owned);
        let arguments = lines
            .by_ref()
            .take_while(|line| line != "--stdio--")
            .collect();
        (arguments, lines.collect())
    }
}

fn ids(applications: &[desktop_linux::Application]) -> Vec<&str> {
    applications
        .iter()
        .map(|application| application.desktop_id.as_str())
        .collect()
}

fn in_terminal(terminal: TerminalChoice) -> LaunchContext {
    LaunchContext {
        terminal,
        activation_token: None,
    }
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

#[tokio::test]
async fn applications_come_in_default_recommended_and_related_groups() {
    let (_, _one_at_a_time) = fixture().await;
    let applications = applications_for_type(MARKDOWN.to_owned(), &[])
        .await
        .unwrap();

    assert_eq!(
        applications
            .default
            .map(|default| default.desktop_id)
            .as_deref(),
        Some("bennu-viewer.desktop")
    );
    // 默认的不再出现；没写文件字段码的接不了文件，不列；菜单里不显示的照样是这种类型的程序
    // （存成默认的自定义命令就是这样）。
    assert_eq!(
        ids(&applications.recommended),
        ["bennu-reader.desktop", "bennu-markdown-menuless.desktop"]
    );
    assert_eq!(ids(&applications.related), ["bennu-editor.desktop"]);
}

#[tokio::test]
async fn other_applications_are_every_shown_program_that_takes_files() {
    let (_, _one_at_a_time) = fixture().await;
    let applications = other_applications(&[]).await.unwrap();

    assert_eq!(
        ids(&applications),
        [
            "bennu-console-app.desktop",
            "bennu-editor.desktop",
            "kitty-open.desktop",
            "bennu-other.desktop",
            "bennu-reader.desktop",
            "bennu-viewer.desktop",
        ]
    );
}

#[tokio::test]
async fn names_follow_the_interface_language() {
    let (_, _one_at_a_time) = fixture().await;
    let zh = &["zh_CN", "zh"];
    let default = default_application(MARKDOWN.to_owned(), zh).await.unwrap();
    assert_eq!(
        default.map(|default| default.name).as_deref(),
        Some("查看器")
    );
    let default = default_application(MARKDOWN.to_owned(), &[]).await.unwrap();
    assert_eq!(
        default.map(|default| default.name).as_deref(),
        Some("Viewer")
    );

    let terminals = installed_terminals(zh).await;
    assert!(terminals.iter().any(|terminal| terminal.name == "终端"));
}

#[tokio::test]
async fn the_default_program_opens_a_file_with_its_input_and_output_detached() {
    let (fixture, _one_at_a_time) = fixture().await;
    let document = fixture.document("notes.md");

    open_path(&document, MARKDOWN, &in_terminal(TerminalChoice::Automatic))
        .await
        .unwrap();

    let (arguments, stdio) = fixture.record_of("viewer").await;
    assert_eq!(arguments, [text(&document)]);
    assert_eq!(stdio, ["/dev/null"; 3]);
}

#[tokio::test]
async fn a_type_without_a_default_program_says_so() {
    let (fixture, _one_at_a_time) = fixture().await;
    let document = fixture.document("data.bin");

    let error = open_path(
        &document,
        "application/x-bennu-nothing",
        &in_terminal(TerminalChoice::Automatic),
    )
    .await
    .unwrap_err();

    assert!(
        matches!(&error, OpenError::NoDefaultApplication { mime_type, .. } if mime_type == "application/x-bennu-nothing"),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_chosen_program_gets_every_file_at_once() {
    let (fixture, _one_at_a_time) = fixture().await;
    let first = fixture.document("one.md");
    let second = fixture.document("two words.md");

    open_paths_with(
        vec![first.clone(), second.clone()],
        ApplicationLaunch::Installed("bennu-editor.desktop".to_owned()),
        None,
        &in_terminal(TerminalChoice::Automatic),
    )
    .await
    .unwrap();

    let (arguments, _) = fixture.record_of("editor").await;
    assert_eq!(arguments, [text(&first), text(&second)]);
}

#[tokio::test]
async fn files_are_grouped_by_their_default_program() {
    let (fixture, _one_at_a_time) = fixture().await;
    let file = |name: &str, mime_type: &str| (fixture.document(name), mime_type.to_owned());
    let pictures = [
        file("a.picture", "application/x-bennu-picture"),
        file("b.picture", "application/x-bennu-picture"),
    ];
    let singles = [
        file("a.single", "application/x-bennu-single"),
        file("b.single", "application/x-bennu-single"),
    ];
    let unknown = file("c.bin", "application/x-bennu-nothing");

    let openings = default_openings(vec![
        pictures[0].clone(),
        singles[0].clone(),
        pictures[1].clone(),
        unknown.clone(),
        singles[1].clone(),
    ])
    .await
    .unwrap();

    let paths = |files: &[(PathBuf, String)]| files.iter().map(|(path, _)| path.clone()).collect();
    assert_eq!(
        openings.by_application,
        [
            DefaultOpening {
                desktop_id: "bennu-gallery.desktop".to_owned(),
                paths: paths(&pictures),
                windows: 1,
            },
            DefaultOpening {
                desktop_id: "bennu-single.desktop".to_owned(),
                paths: paths(&singles),
                windows: 2,
            },
        ]
    );
    assert_eq!(openings.without_default, [unknown.0]);
    assert_eq!(openings.windows(), 3);
}

#[tokio::test]
async fn setting_the_default_is_remembered() {
    let (fixture, _one_at_a_time) = fixture().await;
    let document = fixture.document("chosen.md");

    open_paths_with(
        vec![document],
        ApplicationLaunch::Installed("bennu-editor.desktop".to_owned()),
        Some("text/x-bennu-chosen".to_owned()),
        &in_terminal(TerminalChoice::Automatic),
    )
    .await
    .unwrap();
    fixture.record_of("editor").await;

    let default = default_application("text/x-bennu-chosen".to_owned(), &[])
        .await
        .unwrap();
    assert_eq!(
        default.map(|default| default.desktop_id).as_deref(),
        Some("bennu-editor.desktop")
    );
    let mimeapps = fs::read_to_string(fixture.config_home.join("mimeapps.list")).unwrap();
    assert!(
        mimeapps.contains("text/x-bennu-chosen=bennu-editor.desktop"),
        "{mimeapps}"
    );
}

#[tokio::test]
async fn a_command_gets_the_file_last() {
    let (fixture, _one_at_a_time) = fixture().await;
    let document = fixture.document("command.md");

    open_paths_with(
        vec![document.clone()],
        ApplicationLaunch::Command {
            command_line: format!("{} --from-command", fixture.program("viewer")),
            host: CommandHost::Direct,
        },
        None,
        &in_terminal(TerminalChoice::Automatic),
    )
    .await
    .unwrap();

    let (arguments, stdio) = fixture.record_of("viewer").await;
    assert_eq!(arguments, ["--from-command".to_owned(), text(&document)]);
    assert_eq!(stdio, ["/dev/null"; 3]);
}

#[tokio::test]
async fn a_command_made_the_default_is_saved_as_a_program() {
    let (fixture, _one_at_a_time) = fixture().await;
    let document = fixture.document("saved.md");

    open_paths_with(
        vec![document.clone()],
        ApplicationLaunch::Command {
            command_line: format!("{} --saved", fixture.program("viewer")),
            host: CommandHost::Direct,
        },
        Some("text/x-bennu-saved".to_owned()),
        &in_terminal(TerminalChoice::Automatic),
    )
    .await
    .unwrap();

    let (arguments, _) = fixture.record_of("viewer").await;
    assert_eq!(arguments, ["--saved".to_owned(), text(&document)]);
    let saved = default_application("text/x-bennu-saved".to_owned(), &[])
        .await
        .unwrap()
        .expect("the command became the default");
    assert!(saved.desktop_id.starts_with("userapp-"), "{saved:?}");
    assert!(fixture
        .data_home
        .join("applications")
        .join(&saved.desktop_id)
        .is_file());
}

#[tokio::test]
async fn a_terminal_command_made_the_default_still_runs_in_the_terminal() {
    let (fixture, _one_at_a_time) = fixture().await;
    let document = fixture.document("saved terminal.md");
    let terminal = in_terminal(TerminalChoice::DesktopEntry(
        "bennu-term.desktop".to_owned(),
    ));

    open_paths_with(
        vec![document.clone()],
        ApplicationLaunch::Command {
            command_line: format!("{} --saved-in-terminal", fixture.program("viewer")),
            host: CommandHost::Terminal,
        },
        Some("text/x-bennu-saved-terminal".to_owned()),
        &terminal,
    )
    .await
    .unwrap();

    let expected = [
        "-x".to_owned(),
        fixture.program("viewer"),
        "--saved-in-terminal".to_owned(),
        text(&document),
    ];
    assert_eq!(fixture.record_of("term").await.0, expected);
    // 下次双击走默认程序，也一样套上终端。
    open_path(&document, "text/x-bennu-saved-terminal", &terminal)
        .await
        .unwrap();
    assert_eq!(fixture.record_of("term").await.0, expected);
}

#[tokio::test]
async fn programs_that_need_a_terminal_run_in_the_chosen_one() {
    let (fixture, _one_at_a_time) = fixture().await;
    let document = fixture.document("console.txt");

    open_paths_with(
        vec![document.clone()],
        ApplicationLaunch::Installed("bennu-console-app.desktop".to_owned()),
        None,
        &in_terminal(TerminalChoice::DesktopEntry(
            "bennu-term.desktop".to_owned(),
        )),
    )
    .await
    .unwrap();

    let (arguments, stdio) = fixture.record_of("term").await;
    assert_eq!(
        arguments,
        [
            "-x".to_owned(),
            fixture.program("console-app"),
            "--flag".to_owned(),
            text(&document),
        ]
    );
    assert_eq!(stdio, ["/dev/null"; 3]);
}

#[tokio::test]
async fn a_command_can_run_in_the_automatic_terminal() {
    let (fixture, _one_at_a_time) = fixture().await;
    let document = fixture.document("in terminal.md");

    open_paths_with(
        vec![document.clone()],
        ApplicationLaunch::Command {
            command_line: format!("{} --in-terminal", fixture.program("viewer")),
            host: CommandHost::Terminal,
        },
        None,
        &in_terminal(TerminalChoice::Automatic),
    )
    .await
    .unwrap();

    // 「自动」先用 mimeapps.list 里 x-scheme-handler/terminal 的默认终端。
    let (arguments, _) = fixture.record_of("user-term").await;
    assert_eq!(
        arguments,
        [
            "--new".to_owned(),
            "-e".to_owned(),
            fixture.program("viewer"),
            "--in-terminal".to_owned(),
            text(&document),
        ]
    );
}

#[tokio::test]
async fn a_missing_terminal_is_reported() {
    let (fixture, _one_at_a_time) = fixture().await;
    let error = open_paths_with(
        vec![fixture.document("nowhere.txt")],
        ApplicationLaunch::Installed("bennu-console-app.desktop".to_owned()),
        None,
        &in_terminal(TerminalChoice::DesktopEntry("gone.desktop".to_owned())),
    )
    .await
    .unwrap_err();

    assert!(
        matches!(error, OpenError::TerminalUnavailable { .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn installed_terminals_are_the_standalone_shown_ones() {
    let (_, _one_at_a_time) = fixture().await;
    let terminals = installed_terminals(&[]).await;

    assert_eq!(
        terminals
            .iter()
            .map(|terminal| terminal.desktop_id.as_str())
            .collect::<Vec<_>>(),
        [
            "bennu-term.desktop",
            "org.bennu.renamed-term.desktop",
            "bennu-user-term.desktop",
        ]
    );
}

/// 设置里存的终端改了 desktop ID：用装着的同一个程序起，不报找不到（B-017）。
#[tokio::test]
async fn a_terminal_that_changed_its_desktop_id_still_runs_programs() {
    let (fixture, _one_at_a_time) = fixture().await;
    let document = fixture.document("renamed.txt");

    open_paths_with(
        vec![document.clone()],
        ApplicationLaunch::Installed("bennu-console-app.desktop".to_owned()),
        None,
        &in_terminal(TerminalChoice::DesktopEntry(
            "renamed-term.desktop".to_owned(),
        )),
    )
    .await
    .unwrap();

    let (arguments, _) = fixture.record_of("term").await;
    assert_eq!(
        arguments,
        [
            "--renamed".to_owned(),
            "-x".to_owned(),
            fixture.program("console-app"),
            "--flag".to_owned(),
            text(&document),
        ]
    );
}

/// 命令没写文件字段码：选的文件一次全交给一个进程，在终端里跑也只开一个终端（B-020）。
#[tokio::test]
async fn a_command_gets_every_file_at_once_even_in_a_terminal() {
    let (fixture, _one_at_a_time) = fixture().await;
    let first = fixture.document("first of two.md");
    let second = fixture.document("second of two.md");

    open_paths_with(
        vec![first.clone(), second.clone()],
        ApplicationLaunch::Command {
            command_line: format!("{} --both", fixture.program("viewer")),
            host: CommandHost::Direct,
        },
        None,
        &in_terminal(TerminalChoice::Automatic),
    )
    .await
    .unwrap();
    assert_eq!(
        fixture.record_of("viewer").await.0,
        ["--both".to_owned(), text(&first), text(&second)]
    );

    open_paths_with(
        vec![first.clone(), second.clone()],
        ApplicationLaunch::Command {
            command_line: format!("{} --both-in-terminal", fixture.program("viewer")),
            host: CommandHost::Terminal,
        },
        None,
        &in_terminal(TerminalChoice::DesktopEntry(
            "bennu-term.desktop".to_owned(),
        )),
    )
    .await
    .unwrap();
    assert_eq!(
        fixture.record_of("term").await.0,
        [
            "-x".to_owned(),
            fixture.program("viewer"),
            "--both-in-terminal".to_owned(),
            text(&first),
            text(&second),
        ]
    );
}

#[tokio::test]
async fn program_icons_are_found_in_the_chosen_theme_then_hicolor() {
    let (fixture, _one_at_a_time) = fixture().await;
    let applications = applications_for_type(MARKDOWN.to_owned(), &[])
        .await
        .unwrap();
    let icon_of = |desktop_id: &str| {
        let listed = applications.default.iter();
        listed
            .chain(&applications.recommended)
            .chain(&applications.related)
            .find(|application| application.desktop_id == desktop_id)
            .and_then(|application| application.icon.clone())
    };
    let named = |name: &str| ApplicationIcon::Named(name.to_owned());

    assert_eq!(icon_of("bennu-viewer.desktop"), Some(named("bennu-viewer")));
    // 旧写法带的后缀 GIO 去掉；写绝对路径的就是那个文件。
    assert_eq!(icon_of("bennu-editor.desktop"), Some(named("bennu-editor")));
    let reader_icon = ApplicationIcon::File(fixture.reader_icon());
    assert_eq!(icon_of("bennu-reader.desktop"), Some(reader_icon.clone()));

    let find =
        |icon: &ApplicationIcon, theme| application_icon_file(icon, &IconTheme::load(theme), 48);
    assert_eq!(
        find(&named("bennu-viewer"), Some("BennuTheme")),
        Some(fixture.icons.join("BennuTheme/48x48/apps/bennu-viewer.png"))
    );
    assert_eq!(
        find(&named("bennu-editor"), Some("BennuTheme")),
        Some(fixture.icons.join("hicolor/scalable/apps/bennu-editor.svg"))
    );
    assert_eq!(
        find(&named("bennu-viewer"), None),
        Some(fixture.icons.join("hicolor/48x48/apps/bennu-viewer.png"))
    );
    assert_eq!(find(&named("bennu-nowhere"), Some("BennuTheme")), None);
    assert_eq!(find(&reader_icon, None), Some(fixture.reader_icon()));
}
