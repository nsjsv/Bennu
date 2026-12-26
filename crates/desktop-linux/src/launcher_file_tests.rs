use super::*;
use LauncherSwitch as Switch;
use LauncherText as Text;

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
Actions=window;lost;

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
    assert_eq!(chinese[Text::Name], "编辑器");
    assert_eq!(chinese[Text::Comment], "Edit text");
    assert_eq!(chinese[Text::Command], "editor --new \"%U\"");
    assert_eq!(chinese[Text::WorkingDirectory], "/opt/editor");
    assert!(!chinese[Switch::InTerminal]);
    assert_eq!(read(None)[Text::Name], "Editor");
}

#[test]
fn only_what_changed_is_written() {
    assert_eq!(changed(PROGRAM, Some("zh_CN"), |_| {}), PROGRAM);
    assert_eq!(
        changed(PROGRAM, Some("zh_CN"), |launcher| {
            launcher[Text::Name] = "写字".to_owned();
            launcher[Switch::InTerminal] = true;
        }),
        PROGRAM
            .replace("Name[zh_CN]=编辑器", "Name[zh_CN]=写字")
            .replace("Terminal=false", "Terminal=true")
    );
    // 没有这种语言的那一份时，显示的、改的都是不分语言的。
    assert_eq!(
        changed(PROGRAM, None, |launcher| launcher[Text::Name] =
            "Pad".to_owned()),
        PROGRAM.replace("Name=Editor", "Name=Pad")
    );
}

#[test]
fn an_emptied_value_goes_away_without_showing_another_language() {
    assert_eq!(
        changed(PROGRAM, Some("zh_CN"), |launcher| {
            launcher[Text::WorkingDirectory].clear();
            launcher[Text::Comment].clear();
        }),
        PROGRAM
            .replace("Path=/opt/editor\n", "")
            .replace("Comment=Edit text\n", "")
    );
    let translated = PROGRAM.replace("Comment=Edit text", "Comment=Edit text\nComment[zh]=改文字");
    let emptied = changed(&translated, Some("zh_CN"), |launcher| {
        launcher[Text::Comment].clear()
    });
    assert_eq!(
        Launcher::read(&emptied, Some("zh_CN")).unwrap()[Text::Comment],
        ""
    );
    assert_eq!(
        Launcher::read(&emptied, None).unwrap()[Text::Comment],
        "Edit text"
    );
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
            launcher[Text::Command] = command.to_owned();
        });
        assert_eq!(Launcher::read(&text, None).unwrap().command_line(), command);
    }
}

/// 每一项存下去、再读出来都是填的那样，别的一项不动。
#[test]
fn every_key_reads_back_as_it_was_filled_in() {
    let before = Launcher::read(PROGRAM, Some("zh_CN")).unwrap();
    let survives = |change: &dyn Fn(&mut Launcher)| {
        let mut after = before.clone();
        change(&mut after);
        assert_ne!(after, before);
        let text = after.write_changes(&before, PROGRAM, Some("zh_CN"));
        let read = Launcher::read(&text.unwrap(), Some("zh_CN")).unwrap();
        assert_eq!(read, after);
    };
    for (text, _) in TEXT_KEYS {
        survives(&|launcher| launcher[text] = r"新的 a;b \ c".to_owned());
    }
    survives(&|launcher| launcher[Text::Environment] = "LANG=C A='1 2'".to_owned());
    for (list, _) in LIST_KEYS {
        survives(&|launcher| {
            launcher[list] = ["头", "a;b", r"c\d"].map(str::to_owned).into();
        });
    }
    for (switch, _) in SWITCH_KEYS {
        survives(&|launcher| launcher[switch] = true);
    }
}

#[test]
fn variables_before_the_command_are_told_apart_from_it() {
    for (line, environment, command) in [
        (
            r#"env A=1 B="2 3" editor %U"#,
            r#"A=1 B="2 3""#,
            "editor %U",
        ),
        ("/usr/bin/env  A=1  editor", "A=1", "editor"),
        // 不只是设环境变量的，拆开意思就变了。
        ("env -u A editor", "", "env -u A editor"),
        ("env editor A=1", "", "env editor A=1"),
        ("env A=1", "", "env A=1"),
        ("envoy A=1 editor", "", "envoy A=1 editor"),
        (r#"env "A=1"#, "", r#"env "A=1"#),
    ] {
        assert_eq!(split_environment(line), (environment, command), "{line}");
    }
}

#[test]
fn shortcuts_come_and_go_with_all_that_was_written_about_them() {
    let read = Launcher::read(PROGRAM, None).unwrap();
    // 列了名字、没有内容的不给看。
    assert_eq!(read.shortcuts.len(), 1);
    assert_eq!(read.shortcuts[0].name, "New Window");

    let more = changed(PROGRAM, None, |launcher| {
        launcher.add_shortcut();
        let added = &mut launcher.shortcuts[1];
        added.name = "Private".to_owned();
        added.command = "editor --private".to_owned();
    });
    assert_eq!(
        more,
        PROGRAM.replace("window;lost;", "window;lost;action-1;")
            + "\n[Desktop Action action-1]\nName=Private\nExec=editor --private\n"
    );
    let fewer = changed(&more, None, |launcher| {
        launcher.shortcuts.remove(0);
    });
    assert!(!fewer.contains("editor --window"));
    assert!(fewer.contains("Actions=lost;action-1;"));
}

/// 不认得的键照文件里的样子给看，分语言的给看界面语言的那一份。
#[test]
fn keys_nobody_knows_can_be_edited_as_they_are_written() {
    let text = "[Desktop Entry]\nType=Application\nName=x\nVersion=1.0\nX-Full=x\nX-Full[zh]=全\n";
    let read = Launcher::read(text, Some("zh_CN")).unwrap();
    let keys: Vec<&str> = read.others.iter().map(|other| other.key.as_str()).collect();
    assert_eq!(keys, ["Version", "X-Full[zh]"]);
    let edited = changed(text, Some("zh_CN"), |launcher| {
        launcher.others[0].value.clear();
        launcher.others[1].value = r"a\sb".to_owned();
    });
    assert_eq!(
        edited,
        text.replace("Version=1.0\n", "").replace("=全", r"=a\sb")
    );
}

#[test]
fn a_command_with_escapes_the_format_rejects_can_still_be_edited() {
    let text = "[Desktop Entry]\nType=Application\nName=x\nExec=sh -c \"echo \\\"hi\\\"\"\n";
    let launcher = Launcher::read(text, None).unwrap();
    assert_eq!(launcher[Text::Command], r#"sh -c "echo \"hi\"""#);
    // 没动命令就不改写它。
    let renamed = changed(text, None, |launcher| launcher[Text::Name] = "y".to_owned());
    assert_eq!(renamed, text.replace("Name=x", "Name=y"));
}

#[test]
fn a_link_has_an_address_instead_of_a_command() {
    let text = crate::web_link_desktop_entry("https://example.com/", "Example");
    let launcher = Launcher::read(&text, Some("zh_CN")).unwrap();
    assert_eq!(launcher.kind, LauncherKind::Link);
    assert_eq!(launcher[Text::Address], "https://example.com/");
    let moved = changed(&text, Some("zh_CN"), |launcher| {
        launcher[Text::Address] = "https://example.org/".to_owned();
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
        problem(|launcher| launcher[Text::Name] = "  ".to_owned()),
        Some(LauncherProblem::NameMissing)
    );
    assert_eq!(
        problem(|launcher| launcher[Text::Command].clear()),
        Some(LauncherProblem::CommandMissing)
    );
    assert!(matches!(
        problem(|launcher| launcher[Text::Command] = "sh -c \"open".to_owned()),
        Some(LauncherProblem::CommandUnreadable(_))
    ));
    // 由总线启动的程序可以没有命令，改别的不拦。
    let mut without_command = before.clone();
    without_command[Text::Command].clear();
    let mut renamed = without_command.clone();
    renamed[Text::Name] = "Pad".to_owned();
    assert_eq!(renamed.problem_after(&without_command), None);
    assert_eq!(
        problem(|launcher| {
            launcher[Text::Command].clear();
            launcher[Switch::ThroughBus] = true;
        }),
        None
    );
    assert_eq!(
        problem(|launcher| launcher[Text::Environment] = "A=1 loose".to_owned()),
        Some(LauncherProblem::EnvironmentUnreadable)
    );
    assert_eq!(
        problem(Launcher::add_shortcut),
        Some(LauncherProblem::ShortcutNameMissing)
    );
    assert_eq!(
        problem(|launcher| launcher.shortcuts[0].command.clear()),
        Some(LauncherProblem::ShortcutCommandMissing(
            "New Window".to_owned()
        ))
    );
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
