use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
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
    let command = launcher.directory_command(Path::new("/tmp"), None);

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
        let command = launcher.directory_command(directory, None);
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
fn automatic_terminal_follows_system_preferences_before_desktop_defaults() {
    const EXPECTED: &str = "BENNU_TEST_TERMINAL_PREFIX";
    if let Ok(expected) = env::var(EXPECTED) {
        let launcher = terminal_launcher_now(&TerminalChoice::Automatic);
        assert_eq!(
            launcher.map(|terminal| terminal.exec_prefix()),
            (!expected.is_empty()).then_some(expected)
        );
        return;
    }

    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let apps = home.join("applications");
    fs::create_dir(&apps).unwrap();
    let install = |id: &str, exec: &str| {
        let entry = terminal_entry(exec, "");
        fs::write(
            apps.join(id),
            format!("[Desktop Entry]\nType=Application\n{entry}"),
        )
        .unwrap();
    };
    let check = |desktop: &str, expected: &str| {
        let child = std::process::Command::new(env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env_clear()
            .env("HOME", home)
            .env("PATH", home)
            .env("XDG_DATA_HOME", home)
            .env("XDG_CONFIG_HOME", home)
            .env("XDG_DATA_DIRS", home.join("system"))
            .env("XDG_CONFIG_DIRS", home.join("system"))
            .env("XDG_CURRENT_DESKTOP", desktop)
            .env("GSETTINGS_BACKEND", "keyfile")
            .env("GSETTINGS_SCHEMA_DIR", home)
            .env(EXPECTED, expected)
            .output()
            .unwrap();
        assert!(child.status.success(), "{desktop}: {expected}: {child:?}");
    };

    check("ubuntu:GNOME", "");
    let put_program = |name: &str, script: &str| {
        let program = home.join(name);
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    };
    for program in [
        "ghostty",
        "gnome-terminal",
        "konsole",
        "kgx",
        "xfce4-terminal",
    ] {
        put_program(program, "");
    }
    install("com.mitchellh.ghostty.desktop", "ghostty");
    check("ubuntu:GNOME", "ghostty -e");
    install("org.gnome.Terminal.desktop", "gnome-terminal");
    install("org.kde.konsole.desktop", "konsole");
    fs::write(home.join(XDG_TERMINAL_EXEC), "").unwrap();
    check("ubuntu:GNOME", "gnome-terminal --");
    check("KDE", "konsole -e");
    install("org.gnome.Console.desktop", "kgx");
    install("xfce4-terminal.desktop", "xfce4-terminal");
    check("ubuntu:GNOME", "kgx -e");
    check("Xfce", "xfce4-terminal -x");
    // 链接到哪个终端就是哪个；链到别的脚本上的认不出，还用它。
    let linked = home.join(X_TERMINAL_EMULATOR);
    symlink("konsole", &linked).unwrap();
    check("ubuntu:GNOME", "konsole -e");
    fs::remove_file(&linked).unwrap();
    put_program(X_TERMINAL_EMULATOR, "");
    check("ubuntu:GNOME", "x-terminal-emulator -e");
    // 说得出会起哪个终端的就直接起那个；说的不是装着的终端，还用它。
    put_program(
        XDG_TERMINAL_EXEC,
        "#!/bin/sh\n[ \"$*\" = --print-id ] && echo org.kde.konsole.desktop\n",
    );
    check("ubuntu:GNOME", "x-terminal-emulator -e");
    fs::remove_file(&linked).unwrap();
    check("ubuntu:GNOME", "konsole -e");
    put_program(
        XDG_TERMINAL_EXEC,
        "#!/bin/sh\n# --print-id\necho org.kde.konsole.desktop:new-tab\n",
    );
    check("ubuntu:GNOME", XDG_TERMINAL_EXEC);
    // 旧的不认这个选项，会当成命令真去跑：不能问它。
    let ran = home.join("ran");
    put_program(
        XDG_TERMINAL_EXEC,
        &format!("#!/bin/sh\n: > '{}'\n", ran.display()),
    );
    check("ubuntu:GNOME", XDG_TERMINAL_EXEC);
    assert!(!ran.exists(), "没有真的开终端");

    let globals = home.join("kdeglobals");
    fs::write(
        &globals,
        "[General]\nTerminalService=gone.desktop\nTerminalApplication=ghostty --other\n",
    )
    .unwrap();
    check("KDE", XDG_TERMINAL_EXEC);
    install("custom.desktop", "ghostty --new-window");
    fs::write(
        &globals,
        "[General]\nTerminalApplication=ghostty --new-window\n",
    )
    .unwrap();
    check("KDE", "ghostty --new-window -e");
    check("ubuntu:GNOME", XDG_TERMINAL_EXEC);
    fs::write(
        globals,
        "[Other][Group]\n[General]\nTerminalApplication=ghostty\nTerminalService=org.gnome.Terminal\n",
    )
    .unwrap();
    check("KDE", "gnome-terminal --");
    fs::write(
        home.join("terminal.gschema.xml"),
        r#"<schemalist><schema id="org.gnome.desktop.default-applications.terminal" path="/org/gnome/desktop/applications/terminal/">
        <key name="exec" type="s"><default>'gnome-terminal'</default></key></schema></schemalist>"#,
    )
    .unwrap();
    assert!(std::process::Command::new("glib-compile-schemas")
        .arg("--strict")
        .arg(home)
        .status()
        .unwrap()
        .success());
    check("ubuntu:GNOME", XDG_TERMINAL_EXEC);
    let settings = home.join("glib-2.0/settings");
    fs::create_dir_all(&settings).unwrap();
    fs::write(
        settings.join("keyfile"),
        "[org/gnome/desktop/applications/terminal]\nexec='ghostty'\n",
    )
    .unwrap();
    check("ubuntu:GNOME", "ghostty -e");
    fs::write(
        home.join("mimeapps.list"),
        "[Default Applications]\nx-scheme-handler/terminal=org.kde.konsole.desktop\n",
    )
    .unwrap();
    check("KDE", "konsole -e");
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

/// foot 的后台服务和要服务先起来的客户端两种命名都不算终端：1.18 及以前是反向域名的 ID，之后是
/// 短名。只认短名时「自动」会挑中 `org.codeberg.dnkl.foot-server.desktop`（排在
/// `org.codeberg.dnkl.foot.desktop` 前面），开终端不出窗口也不报错（B-017）。
#[test]
fn foot_server_and_client_are_not_terminals_under_either_name() {
    let key_file = glib::KeyFile::new();
    key_file
        .load_from_data(
            &format!(
                "[Desktop Entry]\nType=Application\n{}",
                terminal_entry("sh", "")
            ),
            glib::KeyFileFlags::NONE,
        )
        .unwrap();
    let app = DesktopAppInfo::from_keyfile(&key_file).unwrap();
    for desktop_id in [
        "foot-server.desktop",
        "org.codeberg.dnkl.foot-server.desktop",
        "footclient.desktop",
        "org.codeberg.dnkl.footclient.desktop",
        "org.kde.yakuake.desktop",
    ] {
        assert!(
            standalone_terminal_launcher(desktop_id, &app).is_none(),
            "{desktop_id}"
        );
    }
    for desktop_id in ["foot.desktop", "org.codeberg.dnkl.foot.desktop"] {
        assert!(
            standalone_terminal_launcher(desktop_id, &app).is_some(),
            "{desktop_id}"
        );
    }
}

/// 设置里存的是改名前的 ID：用装着的同一个程序；一模一样的 ID 装着时先用它（B-017）。
#[test]
fn a_chosen_terminal_that_changed_its_desktop_id_is_still_found() {
    let installed = ["kitty.desktop", "org.codeberg.dnkl.foot.desktop"];
    assert_eq!(
        resolve_terminal_id("foot.desktop", installed),
        Some("org.codeberg.dnkl.foot.desktop")
    );
    assert_eq!(
        resolve_terminal_id("org.codeberg.dnkl.foot.desktop", ["foot.desktop"]),
        Some("foot.desktop")
    );
    assert_eq!(
        resolve_terminal_id(
            "foot.desktop",
            ["foot.desktop", "org.codeberg.dnkl.foot.desktop"]
        ),
        Some("foot.desktop")
    );
    // 从旧版存的命令名 `foot` 转来的也一样。
    assert_eq!(
        TerminalChoice::from_config_value("foot"),
        Some(TerminalChoice::DesktopEntry("foot.desktop".to_owned()))
    );
    assert_eq!(resolve_terminal_id("foot.desktop", ["kitty.desktop"]), None);
}
