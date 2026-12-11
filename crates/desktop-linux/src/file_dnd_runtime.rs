use std::io;
use std::thread::{self, JoinHandle};

use smithay_client_toolkit::reexports::calloop::channel::{self, Channel, Sender};

/// 拖放线程（X11）和 Wayland 数据设备线程的所有权句柄：drop 时叫线程退出，等它退完才返回。
///
/// Wayland 的线程借用窗口库的连接，它退完之前连接不能断（只叫它退、不等，关窗时偶尔段错误）；
/// 窗口的面在窗口关掉之前就先摘下（见 `WaylandWindowDnd`）。线程平时阻塞在事件循环里，关闭本身是
/// 一个能叫醒它的事件；它不做会被别人卡住的事（拖出去的内容也是可写时才写），所以等它不会把调用方
/// 卡住。
#[derive(Debug)]
pub struct FileDndRuntime {
    shutdown: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl FileDndRuntime {
    /// 不带线程的句柄：别的 crate 的测试只看命令有没有交给控制器。
    #[cfg(feature = "test-support")]
    pub fn without_thread() -> Self {
        let (shutdown, _) = channel::channel();
        Self {
            shutdown,
            thread: None,
        }
    }
}

impl Drop for FileDndRuntime {
    fn drop(&mut self) {
        // 线程出错时已经自己退了，那头没人收；照样等它。
        let _ = self.shutdown.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 起一个拖放线程：`run` 拿着关闭通道，通道一有动静就该退出。
pub(crate) fn spawn_file_dnd_thread(
    name: &str,
    run: impl FnOnce(Channel<()>) + Send + 'static,
) -> io::Result<FileDndRuntime> {
    let (shutdown, requested) = channel::channel();
    let thread = thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || run(requested))?;
    Ok(FileDndRuntime {
        shutdown,
        thread: Some(thread),
    })
}
