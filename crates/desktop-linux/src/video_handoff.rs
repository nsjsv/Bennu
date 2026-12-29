//! 视频交给播放器时接着放。默认程序是认得的播放器时，在它的启动命令里、文件参数前面插上
//! 开始位置，其余（字段码展开、沙盒的文件转发）照 Desktop Entry 规范交给 GIO；不认得的播放器
//! 没有通用的办法指定从哪开始，照常打开（从头放）。

use std::path::Path;
use std::time::Duration;

use gio::glib;
use gio::prelude::*;
use gio_unix::DesktopAppInfo;

use crate::applications::{application_id, launch, open_path};
use crate::gio_runtime::run_on_gio_thread;
use crate::launch_context::LaunchContext;
use crate::open::OpenError;

/// 用 `mime_type` 的默认程序从 `position` 接着放 `path`；带不上位置时照常打开。
pub async fn open_video_from(
    path: impl AsRef<Path>,
    mime_type: &str,
    position: Duration,
    context: &LaunchContext,
) -> Result<(), OpenError> {
    let path = path.as_ref().to_path_buf();
    let file = path.clone();
    let video_type = mime_type.to_owned();
    let handed_on = context.clone();
    let started = run_on_gio_thread(move |_| async move {
        timed_launch(&video_type, position)
            .is_some_and(|timed| timed.start(&file, &handed_on).is_ok())
    })
    .await?;
    if started {
        return Ok(());
    }
    open_path(path, mime_type, context).await
}

/// 默认程序的启动命令改成从 `position` 开始。不是认得的播放器、要在终端里开的（照常打开时
/// 才会套上用户选的终端）、读不到的为 None。
fn timed_launch(mime_type: &str, position: Duration) -> Option<TimedLaunch> {
    let app = gio::AppInfo::default_for_type(mime_type, false)?
        .downcast::<DesktopAppInfo>()
        .ok()?;
    if app.boolean("Terminal") {
        return None;
    }
    let exec = app.string("Exec")?;
    Some(TimedLaunch {
        command_line: command_line_from(&exec, position)?,
        takes_uris: exec
            .split_whitespace()
            .any(|token| matches!(token, "%u" | "%U")),
        startup_notify: app.boolean("StartupNotify"),
        application_id: application_id(&app),
    })
}

struct TimedLaunch {
    command_line: String,
    application_id: String,
    takes_uris: bool,
    startup_notify: bool,
}

impl TimedLaunch {
    fn start(self, path: &Path, context: &LaunchContext) -> Result<(), OpenError> {
        let mut flags = if self.takes_uris {
            gio::AppInfoCreateFlags::SUPPORTS_URIS
        } else {
            gio::AppInfoCreateFlags::NONE
        };
        if self.startup_notify {
            flags |= gio::AppInfoCreateFlags::SUPPORTS_STARTUP_NOTIFICATION;
        }
        let app = gio::AppInfo::create_from_commandline(&self.command_line, None, flags)
            .map_err(|error| OpenError::Launch {
                application: self.application_id.clone(),
                reason: error.message().to_owned(),
            })?
            .downcast::<DesktopAppInfo>()
            .expect("GIO 从命令行建的就是 DesktopAppInfo");
        launch(&app, &self.application_id, &[path.to_owned()], context)
    }
}

/// `exec` 是认得的播放器时，在文件参数（或 `--`）前面插上开始位置，其余参数原样。
fn command_line_from(exec: &str, position: Duration) -> Option<String> {
    let mut tokens = glib::shell_parse_argv(exec)
        .ok()?
        .into_iter()
        .map(|token| token.into_string().ok())
        .collect::<Option<Vec<_>>>()?;
    let start = start_arguments(player_name(&tokens)?, position)?;
    let at = tokens
        .iter()
        .position(|token| is_placeholder(token) || token == "--")
        .unwrap_or(tokens.len());
    tokens.splice(at..at, start);
    tokens
        .iter()
        .map(|token| exec_token(token))
        .collect::<Option<Vec<_>>>()
        .map(|tokens| tokens.join(" "))
}

/// 程序名：`env 变量=值 程序` 看后面的程序；沙盒里跑的看 `--command=` 或应用 ID。
fn player_name(tokens: &[String]) -> Option<&str> {
    let mut words = tokens.iter().map(String::as_str);
    let mut program = basename(words.next()?);
    if program == "env" {
        program = basename(words.find(|word| !word.contains('=') && !word.starts_with('-'))?);
    }
    if program != "flatpak" {
        return Some(program);
    }
    tokens
        .iter()
        .find_map(|token| token.strip_prefix("--command="))
        .map(basename)
        .or_else(|| {
            tokens.iter().skip(2).map(String::as_str).find(|token| {
                token.contains('.') && !token.starts_with('-') && !is_placeholder(token)
            })
        })
}

fn basename(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// 各播放器在命令行上指定开始位置的写法；不认得的为 None。
fn start_arguments(player: &str, position: Duration) -> Option<Vec<String>> {
    let seconds = format!("{:.3}", position.as_secs_f64());
    Some(match player {
        "mpv" | "io.mpv.Mpv" => vec![format!("--start={seconds}")],
        "vlc" | "cvlc" | "qvlc" | "org.videolan.VLC" => vec![format!("--start-time={seconds}")],
        "celluloid" | "io.github.celluloid_player.Celluloid" => {
            vec![format!("--mpv-start={seconds}")]
        }
        "mplayer" => vec!["-ss".to_owned(), seconds],
        _ => return None,
    })
}

/// 文件参数：字段码，和沙盒转发文件时包在它两边的记号。
fn is_placeholder(token: &str) -> bool {
    matches!(token, "%f" | "%F" | "%u" | "%U" | "@@" | "@@u")
}

/// 一个参数写回 Exec：普通字符原样，带空格等的加引号。带 `%` 的参数要原样留给 GIO 展开，
/// 它展开的值自己会加引号，套在我们的引号里就错了，所以这种参数要加引号时整条放弃（照常打开）。
fn exec_token(token: &str) -> Option<String> {
    let plain = !token.is_empty()
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-./=:@%+,".contains(&byte));
    if plain {
        return Some(token.to_owned());
    }
    if token.contains('%') {
        return None;
    }
    glib::shell_quote(token).into_string().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_emulators::TerminalChoice;

    const AT: Duration = Duration::from_millis(90_500);

    #[test]
    fn known_players_start_where_the_preview_stopped() {
        for (exec, expected) in [
            (
                "mpv --player-operation-mode=pseudo-gui -- %U",
                "mpv --player-operation-mode=pseudo-gui --start=90.500 -- %U",
            ),
            (
                "/usr/bin/vlc --started-from-file %U",
                "/usr/bin/vlc --started-from-file --start-time=90.500 %U",
            ),
            ("celluloid %U", "celluloid --mpv-start=90.500 %U"),
            ("mplayer %F", "mplayer -ss 90.500 %F"),
            ("env LANG=C mpv %U", "env LANG=C mpv --start=90.500 %U"),
            (
                "/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=mpv \
                 --file-forwarding io.mpv.Mpv @@u %U @@",
                "/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=mpv \
                 --file-forwarding io.mpv.Mpv --start=90.500 @@u %U @@",
            ),
            (
                "/usr/bin/flatpak run --file-forwarding org.videolan.VLC @@u %U @@",
                "/usr/bin/flatpak run --file-forwarding org.videolan.VLC --start-time=90.500 \
                 @@u %U @@",
            ),
            // 没有文件字段码：插在最后（GIO 会再补上文件）。
            ("mpv", "mpv --start=90.500"),
        ] {
            assert_eq!(
                command_line_from(exec, AT).as_deref(),
                Some(expected),
                "{exec}"
            );
        }
    }

    #[test]
    fn quoting_survives_and_odd_commands_are_left_alone() {
        assert_eq!(
            command_line_from("\"/opt/My Player/mpv\" %U", AT).as_deref(),
            Some("'/opt/My Player/mpv' --start=90.500 %U")
        );
        // 带 % 的参数要留给 GIO 展开，加不了引号：不改。
        assert_eq!(command_line_from("mpv \"--title=%c video\" %U", AT), None);
        // 不认得的播放器、套了一层 shell 的：不改。
        assert_eq!(command_line_from("showtime %U", AT), None);
        assert_eq!(command_line_from("sh -c \"mpv %f\"", AT), None);
        assert_eq!(command_line_from("mpv \"unterminated", AT), None);
    }

    /// GIO 从命令行建程序时会在末尾再补一个文件字段码；命令里已有 `%U` 时文件只传一次。
    #[test]
    fn the_player_gets_the_start_position_and_the_file_once() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().expect("temp dir");
        let recorded = directory.path().join("arguments");
        let player = directory.path().join("mpv");
        std::fs::write(
            &player,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}.part' && mv '{0}.part' '{0}'\n",
                recorded.display()
            ),
        )
        .expect("write player");
        std::fs::set_permissions(&player, std::fs::Permissions::from_mode(0o755))
            .expect("make player executable");
        let video = directory.path().join("my clip.mkv");
        std::fs::write(&video, b"").expect("write video");

        let exec = format!(
            "{} --player-operation-mode=pseudo-gui -- %U",
            player.display()
        );
        TimedLaunch {
            command_line: command_line_from(&exec, AT).expect("known player"),
            application_id: "mpv.desktop".to_owned(),
            takes_uris: true,
            startup_notify: false,
        }
        .start(
            &video,
            &LaunchContext {
                terminal: TerminalChoice::Automatic,
                activation_token: None,
            },
        )
        .expect("launch");

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !recorded.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let arguments = std::fs::read_to_string(&recorded).expect("player ran");
        assert_eq!(
            arguments.lines().collect::<Vec<_>>(),
            vec![
                "--player-operation-mode=pseudo-gui",
                "--start=90.500",
                "--",
                // 本地文件 GIO 传的是路径。
                video.to_str().expect("utf-8 path"),
            ]
        );
    }
}
