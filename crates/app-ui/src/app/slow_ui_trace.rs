//! 慢操作报警：设了 `FILE_MANAGER_SLOW_UI_TRACE` 时，处理一条消息、重建一次界面占用界面线程超过一帧
//! （4 毫秒）就往 stderr 记一行：耗时和消息的开头。所有操作都经过这两个入口，开着它把各种操作做一遍，
//! 哪个卡住了界面一看便知，不用一处处猜。没设时每条消息只多一次判断。iced、Tondo 两个外壳都经这两个入口。

use std::fmt;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use iced::{window, Element};

use super::FileBrowser;
use crate::model::Message;
use crate::task::{Task, UiTask};

const TRACE_ENV: &str = "FILE_MANAGER_SLOW_UI_TRACE";
const FRAME_BUDGET: Duration = Duration::from_millis(4);

static ENABLED: LazyLock<bool> = LazyLock::new(|| std::env::var_os(TRACE_ENV).is_some());

/// 处理一条消息（两个外壳都经这里）。
pub(crate) fn update(browser: &mut FileBrowser, message: Message) -> Task<Message> {
    if !*ENABLED {
        return browser.update(message);
    }
    let mut label = MessageHead(String::new());
    let _ = fmt::Write::write_fmt(&mut label, format_args!("{message:?}"));
    let started = Instant::now();
    let task = browser.update(message);
    report("update", started.elapsed(), &label.0);
    task
}

/// 重建一次界面（两个外壳都经这里）。
pub(crate) fn view<T>(build: impl FnOnce() -> T) -> T {
    if !*ENABLED {
        return build();
    }
    let started = Instant::now();
    let built = build();
    report("view", started.elapsed(), "");
    built
}

pub(super) fn iced_update(browser: &mut FileBrowser, message: Message) -> iced::Task<Message> {
    update(browser, message).into_iced()
}

pub(super) fn iced_view(browser: &FileBrowser, window: window::Id) -> Element<'_, Message> {
    view(|| browser.view(window))
}

fn report(kind: &str, took: Duration, label: &str) {
    if took > FRAME_BUDGET {
        eprintln!("[slow {kind}] {took:?} {label}");
    }
}

/// 消息的开头 100 个字：大消息（10 万项的目录列表）不整个格式化。
struct MessageHead(String);

impl fmt::Write for MessageHead {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.0.len() >= 100 {
            return Err(fmt::Error);
        }
        self.0.push_str(text);
        Ok(())
    }
}
