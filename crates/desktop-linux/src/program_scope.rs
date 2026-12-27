//! 起了就不管的程序（打开方式、终端、右键命令）各进各的 systemd scope，不留在 Bennu 那一组里：留在一起的话，系统
//! 监视器把它们都算成 Bennu（issue #57），内存不够时 systemd 杀一整组，会连着 Bennu 一起杀。
//! 名字照 systemd 给桌面定的 `app-<程序>-<随机>.scope`，监视器从里面认出是哪个程序。
//!
//! 子进程先停在门口（[`ScopeGate`]），组建好了才去跑程序。先跑起来再搬不行：脚本一起来就生出来的子进程留在原来
//! 那一组；程序马上就退出的，搬进去的是个死的，systemd 里剩一个空的组，一直列着。

use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd, RawFd};
use std::thread;
use std::time::Duration;

use futures_util::StreamExt;
use gio::glib::variant::ObjectPath;
use gio::glib::{self, MainContext};
use gio::prelude::*;
use rustix::io::retry_on_intr;
use tokio::process::{Child, Command};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
/// 一般几毫秒就好；systemd 卡住时不能让程序一直停在门口。
const LONGEST_WAIT: Duration = Duration::from_secs(1);
/// systemd 的单元名最长这么多字节。
const LONGEST_UNIT_NAME: usize = 255;

/// 起 `command`，让它进自己的一组。`application` 是 desktop ID，没有 desktop 文件的是程序名；`companions` 是陪着它的
/// 进程（替它收输出的），一起进去。
pub fn spawn_in_own_scope(
    command: &mut Command,
    application: &str,
    companions: &[&Child],
) -> io::Result<Child> {
    let companions = companions
        .iter()
        .map(|companion| companion.id().expect("还没等过它，进程号还在"))
        .collect::<Vec<_>>();
    in_own_scopes(application, &companions, |gate| {
        // SAFETY：`pass` 只用系统调用，不拿锁、不分配内存。
        unsafe {
            command.pre_exec(move || {
                gate.pass();
                Ok(())
            });
        }
        command.spawn()
    })?
}

/// `start` 起程序，可以连着起好几个；它起的每个子进程在换成程序之前要调 [`ScopeGate::pass`]，各进各的一组。
pub(crate) fn in_own_scopes<T>(
    application: &str,
    companions: &[u32],
    start: impl FnOnce(ScopeGate) -> T,
) -> io::Result<T> {
    let (mut arrivals, arrive) = io::pipe()?;
    let (opened, mut open) = io::pipe()?;
    let gate = ScopeGate {
        arrive: arrive.as_raw_fd(),
        opened: opened.as_raw_fd(),
        open: open.as_raw_fd(),
    };
    thread::scope(|threads| {
        // 起程序的那个线程要等子进程换成程序才往下走，所以门由另一个线程开。
        threads.spawn(move || {
            let context = MainContext::new();
            let mut pid = [0; size_of::<u32>()];
            while arrivals.read_exact(&mut pid).is_ok() {
                let mut pids = vec![u32::from_ne_bytes(pid)];
                pids.extend(companions);
                let moving = start_scope(application, &pids);
                let moved = context.block_on(glib::future_with_timeout(LONGEST_WAIT, moving));
                // 程序照样能跑，只是还算在 Bennu 那一组里（没有 systemd 的系统都这样），不用告诉用户。
                match moved {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        tracing::warn!(%error, application, "program stays in the group of Bennu");
                    }
                    Err(_too_long) => {
                        tracing::warn!(application, "systemd did not answer in time");
                    }
                }
                open.write_all(&[1]).expect("这一头还开着，写得进去");
            }
        });
        let started = start(gate);
        // 没有别的子进程要来了，那个线程读到头才会结束。
        drop(arrive);
        Ok(started)
    })
}

/// 子进程停着等的门：报上自己的进程号，等放行。三个都是 Bennu 手里的管道，子进程里是它们的副本。
#[derive(Clone, Copy)]
pub(crate) struct ScopeGate {
    arrive: RawFd,
    opened: RawFd,
    open: RawFd,
}

impl ScopeGate {
    /// 只在子进程里、换成程序之前调。这时别的线程都没了，它们拿着的锁再也不会放：只能用系统调用。
    pub(crate) fn pass(self) {
        // SAFETY：fork 出来的副本，换成程序之前一直开着；关掉的这个后面不再用。
        let (arrive, opened) = unsafe {
            // 自己也拿着放行的这一头的话，Bennu 半路没了就等不到头。
            rustix::io::close(self.open);
            (
                BorrowedFd::borrow_raw(self.arrive),
                BorrowedFd::borrow_raw(self.opened),
            )
        };
        let pid = std::process::id().to_ne_bytes();
        // 报不上、等不来（Bennu 没了）都不拦着程序跑，它只是进不了自己的组。
        if retry_on_intr(|| rustix::io::write(arrive, &pid)).is_ok() {
            let _ = retry_on_intr(|| rustix::io::read(opened, &mut [0; 1]));
        }
    }
}

/// 建好一组、把 `pids` 搬进去才返回。
async fn start_scope(application: &str, pids: &[u32]) -> Result<(), glib::Error> {
    let bus = gio::bus_get_future(gio::BusType::Session).await?;
    // 这条连接整个进程共用，默认总线一断就把进程杀掉。
    bus.set_exit_on_close(false);
    // 回话时只是收下了，搬完了才报这个信号。先听着再说话，不会漏。
    let mut finished = bus.receive_signal_parameters::<(u32, ObjectPath, String, String)>(
        Some(SYSTEMD),
        Some(SYSTEMD_MANAGER),
        Some("JobRemoved"),
        Some(SYSTEMD_PATH),
        None,
        gio::DBusSignalFlags::NONE,
    );
    let name = scope_name(application);
    let properties = vec![
        ("PIDs", pids.to_variant()),
        ("Slice", "app.slice".to_variant()),
        // 出错退出的也收走，不然一直列在失败的单元里。
        ("CollectMode", "inactive-or-failed".to_variant()),
    ];
    let other_units = Vec::<(String, Vec<(String, glib::Variant)>)>::new();
    bus.call_future(
        Some(SYSTEMD),
        SYSTEMD_PATH,
        SYSTEMD_MANAGER,
        "StartTransientUnit",
        Some(&(&name, "fail", properties, other_units).to_variant()),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        -1,
    )
    .await?;
    while let Some(job) = finished.next().await {
        let (_, _, unit, outcome) = job.expect("systemd 的接口定死了是这几样");
        if unit == name {
            return match outcome.as_str() {
                "done" => Ok(()),
                _ => Err(glib::Error::new(gio::IOErrorEnum::Failed, &outcome)),
            };
        }
    }
    Err(glib::Error::new(
        gio::IOErrorEnum::Closed,
        "the session bus is gone",
    ))
}

/// 程序名里的 `-` 和别的特殊字节写成 `\xNN`：`-` 是分段用的。太长的（中文文件名一个字要 12 个字节）只留前面。
fn scope_name(application: &str) -> String {
    let ending = format!("-{}.scope", glib::uuid_string_random().replace('-', ""));
    let application = application.strip_suffix(".desktop").unwrap_or(application);
    let mut name = "app-".to_owned();
    for byte in application.bytes() {
        let written = match byte {
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b':' | b'_' | b'.' => {
                char::from(byte).to_string()
            }
            _ => format!("\\x{byte:02x}"),
        };
        if name.len() + written.len() + ending.len() > LONGEST_UNIT_NAME {
            break;
        }
        name += &written;
    }
    name + &ending
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 监视器按 `-` 分段：中间那段就是程序，前面是 `app`，后面是随机的一段。
    #[test]
    fn the_program_can_be_read_back_from_the_name_of_its_scope() {
        for (application, written) in [
            ("org.kde.kate.desktop", "org.kde.kate"),
            ("google-chrome.desktop", "google\\x2dchrome"),
            ("My App.AppImage", "My\\x20App.AppImage"),
            ("微", "\\xe5\\xbe\\xae"),
        ] {
            let name = scope_name(application);
            let parts = name.split('-').collect::<Vec<_>>();
            assert_eq!(parts[..2], ["app", written], "{name}");
            assert_eq!(parts.len(), 3, "{name}");
            assert!(parts[2].ends_with(".scope"), "{name}");
        }
        assert_ne!(scope_name("mpv"), scope_name("mpv"), "同一个程序能开好几个");
    }

    #[test]
    fn a_long_file_name_still_makes_a_name_systemd_takes() {
        let name = scope_name(&"长".repeat(80));
        assert!(name.len() <= LONGEST_UNIT_NAME, "{name}");
        assert_eq!(name.split('-').count(), 3, "{name}");
        assert!(name.ends_with(".scope"), "{name}");
    }
}
