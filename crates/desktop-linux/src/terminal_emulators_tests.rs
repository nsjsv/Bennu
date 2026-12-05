use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use tempfile::tempdir;

use super::*;

fn write_entry(directory: &Path, desktop_id: &str, body: &str) {
    fs::create_dir_all(directory).unwrap();
    fs::write(
        directory.join(desktop_id),
        format!("[Desktop Entry]\nType=Application\n{body}"),
    )
    .unwrap();
}

fn terminal_entry(exec: &str, extra: &str) -> String {
    format!("Name=Term\nExec={exec}\nCategories=System;TerminalEmulator;\n{extra}")
}

fn launcher_for(desktop_id: &str, body: &str) -> TerminalLauncher {
    let entry = DesktopFile::parse(&format!("[Desktop Entry]\nType=Application\n{body}")).unwrap();
    standalone_terminal_launcher(desktop_id, &entry).unwrap()
}

fn arguments_of(command: &Command) -> Vec<OsString> {
    command.as_std().get_args().map(OsString::from).collect()
}

#[test]
fn installed_terminals_are_the_standalone_entries_in_the_terminal_category() {
    let root = tempdir().unwrap();
    let user = root.path().join("user");
    let system = root.path().join("system");
    write_entry(&system, "kitty.desktop", &terminal_entry("kitty", ""));
    write_entry(
        &system,
        "editor.desktop",
        "Name=Editor\nExec=editor %F\nCategories=Utility;\n",
    );
    write_entry(
        &system,
        "hidden.desktop",
        &terminal_entry("hidden", "Hidden=true\n"),
    );
    write_entry(
        &system,
        "menu-less.desktop",
        &terminal_entry("menu-less", "NoDisplay=true\n"),
    );
    write_entry(
        &system,
        "missing.desktop",
        &terminal_entry("missing", "TryExec=/nonexistent/bennu-test-terminal\n"),
    );
    write_entry(
        &system,
        "present.desktop",
        &terminal_entry("present", "TryExec=/bin/sh\n"),
    );
    write_entry(
        &system,
        "kitty-open.desktop",
        &terminal_entry("kitty +open %U", ""),
    );
    write_entry(
        &system,
        "overridden.desktop",
        &terminal_entry("overridden", ""),
    );
    write_entry(
        &user,
        "overridden.desktop",
        &terminal_entry("overridden", "Hidden=true\n"),
    );
    write_entry(&user, "user-term.desktop", &terminal_entry("user-term", ""));

    let found = scan_terminals(&[user, system], &[])
        .into_iter()
        .map(|terminal| terminal.desktop_id)
        .collect::<Vec<_>>();

    assert_eq!(
        found,
        ["user-term.desktop", "kitty.desktop", "present.desktop"]
    );
}

#[test]
fn terminal_names_use_the_requested_language() {
    let root = tempdir().unwrap();
    write_entry(
        root.path(),
        "term.desktop",
        &terminal_entry("term", "Name[zh_CN]=终端\n"),
    );

    let directories = [root.path().to_path_buf()];
    assert_eq!(
        scan_terminals(&directories, &["zh_CN", "zh"])[0].name,
        "终端"
    );
    assert_eq!(scan_terminals(&directories, &[])[0].name, "Term");
}

#[test]
fn exec_field_codes_are_dropped_and_quoting_is_kept() {
    let launcher = launcher_for(
        "warp.desktop",
        &terminal_entry(r#"warp-terminal --title=%c%% "two words" %U"#, ""),
    );
    let command = launcher.directory_command(Path::new("/tmp"));

    assert_eq!(command.as_std().get_program(), OsStr::new("warp-terminal"));
    assert_eq!(
        arguments_of(&command),
        [OsString::from("--title=%"), OsString::from("two words")]
    );
}

#[test]
fn run_command_puts_the_declared_exec_argument_before_the_program() {
    let run = |desktop_id: &str, extra: &str| {
        let launcher = launcher_for(desktop_id, &terminal_entry("term", extra));
        arguments_of(&launcher.run_command("xdg-open", [OsStr::new("/tmp/a b")]))
    };
    let with = |argument: &str| {
        [argument, "xdg-open", "/tmp/a b"]
            .into_iter()
            .filter(|argument| !argument.is_empty())
            .map(OsString::from)
            .collect::<Vec<_>>()
    };

    assert_eq!(run("a.desktop", "X-TerminalArgExec=--\n"), with("--"));
    assert_eq!(run("a.desktop", "X-ExecArg=-x\n"), with("-x"));
    assert_eq!(run("a.desktop", "X-TerminalArgExec=\n"), with(""));
    assert_eq!(run("a.desktop", ""), with("-e"));
    assert_eq!(run("org.gnome.Terminal.desktop", ""), with("--"));
    assert_eq!(
        run("org.gnome.Terminal.desktop", "X-TerminalArgExec=-e\n"),
        with("-e")
    );
}

#[test]
fn directory_command_sets_the_working_directory_and_the_declared_argument() {
    let directory = Path::new("/tmp/example");
    let open_in = |extra: &str| {
        let launcher = launcher_for("a.desktop", &terminal_entry("term --new-window", extra));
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
    let root = tempdir().unwrap();
    write_entry(root.path(), "a.desktop", &terminal_entry("first", ""));
    write_entry(root.path(), "b.desktop", &terminal_entry("chosen", ""));
    let pick = |default: Option<&str>, xdg_terminal_exec_installed: bool| {
        let terminals = scan_terminals(&[root.path().to_path_buf()], &[]);
        let launcher = automatic_launcher(terminals, default, xdg_terminal_exec_installed).unwrap();
        launcher.program
    };

    assert_eq!(pick(Some("b.desktop"), true), "chosen");
    assert_eq!(pick(Some("gone.desktop"), true), XDG_TERMINAL_EXEC);
    assert_eq!(pick(None, true), XDG_TERMINAL_EXEC);
    assert_eq!(pick(Some("gone.desktop"), false), "first");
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
