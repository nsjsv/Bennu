//! 起别人的程序（打开方式、终端、右键命令、动作里的命令、再开一个自己）用什么环境。
//!
//! 挑显卡只能靠环境变量（Vulkan 加载器、驱动自己去读），得写进本进程的环境。照着继承下去，别人的程序就只
//! 看得见画桌面的那块卡，游戏、渲染软件用不上独显。所以改之前记下原样，起别人的程序时放回去。

use std::ffi::{OsStr, OsString};
use std::process::Command;
use std::sync::OnceLock;

/// 窗口管理器认的激活令牌。本进程环境里的是启动自己那一次的，开第一个窗口时已经用掉，别人拿着没用。
const LAUNCH_TOKENS: [&str; 2] = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"];

static ORIGINALS: OnceLock<Vec<(&'static str, Option<OsString>)>> = OnceLock::new();

/// 改只给本进程看的环境变量（`None` 是去掉）。整个进程只在启动时调一次。
pub fn set_own_environment<'v>(
    variables: impl IntoIterator<Item = (&'static str, Option<&'v str>)>,
) {
    let originals = variables
        .into_iter()
        .map(|(name, value)| {
            let original = std::env::var_os(name);
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
            (name, original)
        })
        .collect();
    ORIGINALS
        .set(originals)
        .expect("本进程的环境只在启动时改一次");
}

/// 别人的程序和本进程不一样的变量：`None` 是不该有。`launch_token` 是窗口管理器给它的激活令牌，它的窗口凭它拿到焦点。
pub fn outside_environment(
    launch_token: Option<&str>,
) -> impl Iterator<Item = (&'static str, Option<&OsStr>)> {
    let originals = ORIGINALS
        .get()
        .into_iter()
        .flatten()
        .map(|(name, original)| (*name, original.as_deref()));
    LAUNCH_TOKENS
        .into_iter()
        .map(move |name| (name, launch_token.map(OsStr::new)))
        .chain(originals)
}

/// 起别人的程序的命令。
pub fn outside_command(program: impl AsRef<OsStr>) -> Command {
    outside_window_command(program, None)
}

/// 起会开窗口的程序的命令，`launch_token` 同上。
pub fn outside_window_command(program: impl AsRef<OsStr>, launch_token: Option<&str>) -> Command {
    let mut command = Command::new(program);
    for (name, value) in outside_environment(launch_token) {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 环境是整个进程的，所以全在一个测试里。
    #[test]
    fn programs_we_open_see_the_environment_we_were_started_with() {
        std::env::set_var("BENNU_TEST_KEPT", "theirs");
        std::env::remove_var("BENNU_TEST_ADDED");
        std::env::set_var("XDG_ACTIVATION_TOKEN", "spent");

        set_own_environment([
            ("BENNU_TEST_KEPT", Some("ours")),
            ("BENNU_TEST_ADDED", Some("ours")),
        ]);

        assert_eq!(std::env::var("BENNU_TEST_KEPT").as_deref(), Ok("ours"));
        assert_eq!(std::env::var("BENNU_TEST_ADDED").as_deref(), Ok("ours"));
        let seen_by = |mut command: Command| {
            let seen = command
                .args([
                    "-c",
                    "printf %s \"${BENNU_TEST_KEPT-none} ${BENNU_TEST_ADDED-none} ${XDG_ACTIVATION_TOKEN-none}\"",
                ])
                .output()
                .expect("run sh");
            String::from_utf8(seen.stdout).expect("text")
        };
        assert_eq!(seen_by(outside_command("sh")), "theirs none none");
        let window = outside_window_command("sh", Some("fresh"));
        assert_eq!(seen_by(window), "theirs none fresh");
    }
}
