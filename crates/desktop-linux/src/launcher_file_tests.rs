use super::*;

const PROGRAM: &str = "\
#!/usr/bin/env xdg-open
# 手写的注释

[Desktop Entry]
Type=Application
Name=Editor
Name[zh_CN]=编辑器
Name[de]=Bearbeiter
Comment=Edit text
Exec=editor --new \"%U\"
Path=/opt/editor
Icon=editor
Terminal=false
X-Vendor-Key=a\\sb

[Desktop Action window]
Name=New Window
Exec=editor --window
";

fn changed(text: &str, locale: Option<&str>, change: impl FnOnce(&mut Launcher)) -> String {
    let before = Launcher::read(text, locale).unwrap();
    let mut after = before.clone();
    change(&mut after);
    after.write_changes(&before, text, locale).unwrap()
}

#[test]
fn a_program_is_read_in_the_language_of_the_interface() {
    let read = |locale| Launcher::read(PROGRAM, locale).unwrap();
    let chinese = read(Some("zh_CN"));
    assert_eq!(chinese.kind, LauncherKind::Application);
    assert_eq!(chinese.name, "编辑器");
    assert_eq!(chinese.comment, "Edit text");
    assert_eq!(chinese.command, "editor --new \"%U\"");
    assert_eq!(chinese.working_directory, "/opt/editor");
    assert!(!chinese.in_terminal);
    assert_eq!(read(None).name, "Editor");
}

#[test]
fn only_what_changed_is_written() {
    assert_eq!(changed(PROGRAM, Some("zh_CN"), |_| {}), PROGRAM);
    assert_eq!(
        changed(PROGRAM, Some("zh_CN"), |launcher| {
            launcher.name = "写字".to_owned();
            launcher.in_terminal = true;
        }),
        PROGRAM
            .replace("Name[zh_CN]=编辑器", "Name[zh_CN]=写字")
            .replace("Terminal=false", "Terminal=true")
    );
    // 没有这种语言的那一份时，显示的、改的都是不分语言的。
    assert_eq!(
        changed(PROGRAM, None, |launcher| launcher.name = "Pad".to_owned()),
        PROGRAM.replace("Name=Editor", "Name=Pad")
    );
}

#[test]
fn an_emptied_value_goes_away_without_showing_another_language() {
    assert_eq!(
        changed(PROGRAM, Some("zh_CN"), |launcher| {
            launcher.working_directory.clear();
            launcher.comment.clear();
        }),
        PROGRAM
            .replace("Path=/opt/editor\n", "")
            .replace("Comment=Edit text\n", "")
    );
    let translated = PROGRAM.replace("Comment=Edit text", "Comment=Edit text\nComment[zh]=改文字");
    let emptied = changed(&translated, Some("zh_CN"), |launcher| {
        launcher.comment.clear()
    });
    assert_eq!(Launcher::read(&emptied, Some("zh_CN")).unwrap().comment, "");
    assert_eq!(Launcher::read(&emptied, None).unwrap().comment, "Edit text");
}

/// 命令里的反斜杠、引号存下去再读出来还是打的那样。
#[test]
fn a_command_reads_back_as_typed() {
    for command in [
        r#"sh -c "echo \"hi\" \\$HOME""#,
        r"env WINEPREFIX=/home/demo/.wine wine C:\\tools\\a.exe",
        " leading and trailing ",
    ] {
        let text = changed(PROGRAM, None, |launcher| {
            launcher.command = command.to_owned();
        });
        assert_eq!(Launcher::read(&text, None).unwrap().command, command);
    }
}

#[test]
fn a_command_with_escapes_the_format_rejects_can_still_be_edited() {
    let text = "[Desktop Entry]\nType=Application\nName=x\nExec=sh -c \"echo \\\"hi\\\"\"\n";
    let launcher = Launcher::read(text, None).unwrap();
    assert_eq!(launcher.command, r#"sh -c "echo \"hi\"""#);
    // 没动命令就不改写它。
    let renamed = changed(text, None, |launcher| launcher.name = "y".to_owned());
    assert_eq!(renamed, text.replace("Name=x", "Name=y"));
}

#[test]
fn a_link_has_an_address_instead_of_a_command() {
    let text = crate::web_link_desktop_entry("https://example.com/", "Example");
    let launcher = Launcher::read(&text, Some("zh_CN")).unwrap();
    assert_eq!(launcher.kind, LauncherKind::Link);
    assert_eq!(launcher.address, "https://example.com/");
    let moved = changed(&text, Some("zh_CN"), |launcher| {
        launcher.address = "https://example.org/".to_owned();
    });
    assert_eq!(
        crate::web_link_of_desktop_entry(&moved).as_deref(),
        Some("https://example.org/")
    );
}

#[test]
fn other_files_are_refused_with_a_reason() {
    assert_eq!(
        Launcher::read("[Desktop Entry]\nType=Directory\nName=x\n", None),
        Err(LauncherFileError::UnsupportedType("Directory".to_owned()))
    );
    for broken in ["", "plain text", "[Desktop Entry]\nName=x\n"] {
        assert!(matches!(
            Launcher::read(broken, None),
            Err(LauncherFileError::Malformed(_))
        ));
    }
}

#[test]
fn a_change_that_would_break_the_launcher_is_refused() {
    let before = Launcher::read(PROGRAM, None).unwrap();
    let problem = |change: fn(&mut Launcher)| {
        let mut after = before.clone();
        change(&mut after);
        after.problem_after(&before)
    };
    assert_eq!(problem(|_| {}), None);
    assert_eq!(
        problem(|launcher| launcher.name = "  ".to_owned()),
        Some(LauncherProblem::NameMissing)
    );
    assert_eq!(
        problem(|launcher| launcher.command.clear()),
        Some(LauncherProblem::CommandMissing)
    );
    assert!(matches!(
        problem(|launcher| launcher.command = "sh -c \"open".to_owned()),
        Some(LauncherProblem::CommandUnreadable(_))
    ));
    // 由总线启动的程序可以没有命令，改别的不拦。
    let without_command = Launcher {
        command: String::new(),
        ..before.clone()
    };
    let renamed = Launcher {
        name: "Pad".to_owned(),
        ..without_command.clone()
    };
    assert_eq!(renamed.problem_after(&without_command), None);
}

#[test]
fn a_launcher_of_the_system_is_saved_as_an_own_copy() {
    let system = [
        PathBuf::from("/home/demo/.local/share/flatpak/exports/share"),
        PathBuf::from("/usr/share/"),
    ];
    let destination = |path: &str| {
        destination_among(
            Path::new(path),
            &system,
            Path::new("/home/demo/.local/share"),
        )
    };
    let own = Path::new("/home/demo/.local/share/applications");
    assert_eq!(
        destination("/usr/share/applications/editor.desktop"),
        own.join("editor.desktop")
    );
    assert_eq!(
        destination("/usr/share/applications/games/chess.desktop"),
        own.join("games-chess.desktop")
    );
    assert_eq!(
        destination("/home/demo/.local/share/flatpak/exports/share/applications/org.x.desktop"),
        own.join("org.x.desktop")
    );
    for itself in [
        "/home/demo/Desktop/editor.desktop",
        "/home/demo/.local/share/applications/wine/a.desktop",
        "/usr/share/doc/editor.desktop",
    ] {
        assert_eq!(destination(itself), Path::new(itself));
    }
}
