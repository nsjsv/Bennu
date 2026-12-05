use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use gio::glib;

use super::*;

// GLib 不认 `Exec` 程序找不到的 desktop 文件，这里的终端都用真有的 `sh`。

fn terminal_entry(exec: &str, extra: &str) -> String {
    format!("Name=Term\nExec={exec}\nCategories=System;TerminalEmulator;\n{extra}")
}

fn launcher_for(desktop_id: &str, body: &str) -> TerminalLauncher {
    let key_file = glib::KeyFile::new();
    key_file
        .load_from_data(
            &format!("[Desktop Entry]\nType=Application\n{body}"),
            glib::KeyFileFlags::NONE,
        )
        .unwrap();
    let app = DesktopAppInfo::from_keyfile(&key_file).unwrap();
    standalone_terminal_launcher(desktop_id, &app).unwrap()
}

fn arguments_of(command: &Command) -> Vec<OsString> {
    command.as_std().get_args().map(OsString::from).collect()
}

#[test]
fn exec_field_codes_are_dropped_and_quoting_is_kept() {
    let launcher = launcher_for(
        "warp.desktop",
        &terminal_entry(r#"sh --title=%c%% "two words" %U"#, ""),
    );
    let command = launcher.directory_command(Path::new("/tmp"));

    assert_eq!(command.as_std().get_program(), OsStr::new("sh"));
    assert_eq!(
        arguments_of(&command),
        [OsString::from("--title=%"), OsString::from("two words")]
    );
}

#[test]
fn exec_prefix_puts_the_declared_exec_argument_after_the_terminal() {
    let prefix = |desktop_id: &str, extra: &str| {
        launcher_for(desktop_id, &terminal_entry("sh", extra)).exec_prefix()
    };

    assert_eq!(prefix("a.desktop", "X-TerminalArgExec=--\n"), "sh --");
    assert_eq!(prefix("a.desktop", "X-ExecArg=-x\n"), "sh -x");
    assert_eq!(prefix("a.desktop", "X-TerminalArgExec=\n"), "sh");
    assert_eq!(prefix("a.desktop", ""), "sh -e");
    assert_eq!(prefix("org.gnome.Terminal.desktop", ""), "sh --");
    assert_eq!(
        prefix("org.gnome.Terminal.desktop", "X-TerminalArgExec=-e\n"),
        "sh -e"
    );
}

#[test]
fn exec_prefix_quotes_spaces_and_keeps_a_literal_percent() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("My Term");
    std::fs::create_dir(&directory).unwrap();
    let program = directory.join("term");
    std::fs::write(&program, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let launcher = launcher_for(
        "a.desktop",
        &terminal_entry(&format!(r#""{}" --title=100%% %U"#, program.display()), ""),
    );

    assert_eq!(
        launcher.exec_prefix(),
        format!("'{}' --title=100%% -e", program.display())
    );
}

#[test]
fn directory_command_sets_the_working_directory_and_the_declared_argument() {
    let directory = Path::new("/tmp/example");
    let open_in = |extra: &str| {
        let launcher = launcher_for("a.desktop", &terminal_entry("sh --new-window", extra));
        let command = launcher.directory_command(directory);
        assert_eq!(command.as_std().get_current_dir(), Some(directory));
        arguments_of(&command)
    };

    assert_eq!(open_in(""), [OsString::from("--new-window")]);
    assert_eq!(
        open_in("X-TerminalArgDir=--working-directory=\n"),
        [
            OsString::from("--new-window"),
            OsString::from("--working-directory=/tmp/example"),
        ]
    );
    assert_eq!(
        open_in("X-TerminalArgDir=-d\n"),
        [
            OsString::from("--new-window"),
            OsString::from("-d"),
            OsString::from("/tmp/example"),
        ]
    );
}

#[test]
fn automatic_choice_tries_the_system_default_then_xdg_terminal_exec_then_the_first_found() {
    let pick = |default: Option<&str>, xdg_terminal_exec_installed: bool| {
        let terminals = [("a.desktop", "sh first"), ("b.desktop", "sh chosen")]
            .into_iter()
            .map(|(desktop_id, exec)| ScannedTerminal {
                desktop_id: desktop_id.to_owned(),
                launcher: launcher_for(desktop_id, &terminal_entry(exec, "")),
            })
            .collect();
        let launcher = automatic_launcher(terminals, default, xdg_terminal_exec_installed).unwrap();
        launcher.exec_prefix()
    };

    assert_eq!(pick(Some("b.desktop"), true), "sh chosen -e");
    assert_eq!(pick(Some("gone.desktop"), true), XDG_TERMINAL_EXEC);
    assert_eq!(pick(None, true), XDG_TERMINAL_EXEC);
    assert_eq!(pick(Some("gone.desktop"), false), "sh first -e");
    assert!(automatic_launcher(Vec::new(), None, false).is_none());
}

#[test]
fn terminal_choice_config_values_round_trip_and_old_command_names_keep_their_terminal() {
    for choice in [
        TerminalChoice::Automatic,
        TerminalChoice::DesktopEntry("com.system76.CosmicTerm.desktop".to_owned()),
    ] {
        assert_eq!(
            TerminalChoice::from_config_value(choice.config_value()),
            Some(choice)
        );
    }
    assert_eq!(
        TerminalChoice::from_config_value("konsole"),
        Some(TerminalChoice::DesktopEntry(
            "org.kde.konsole.desktop".to_owned()
        ))
    );
    for automatic in ["automatic", "xdg-terminal-exec"] {
        assert_eq!(
            TerminalChoice::from_config_value(automatic),
            Some(TerminalChoice::Automatic)
        );
    }
    assert_eq!(TerminalChoice::from_config_value("missing-terminal"), None);
}
