//! 请求处理到一半要问主程序（内存预算、字体）时用的那条 socket。请求循环开始前设一次；测试里不设，
//! 问什么都当没有回答。

use std::os::fd::BorrowedFd;
use std::sync::OnceLock;

use sandboxed_decoding::protocol::{ParentMessage, WorkerMessage};
use sandboxed_decoding::transport::{recv_blocking, send_blocking, Received};

static SOCKET: OnceLock<BorrowedFd<'static>> = OnceLock::new();

/// 连上以后 panic 也告诉主程序一声（默认的处理照样把它写到 stderr）。
pub(crate) fn connect(socket: BorrowedFd<'static>) {
    let _ = SOCKET.set(socket);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        let message: String = info.to_string().chars().take(1000).collect();
        let _ = send_blocking(socket, &WorkerMessage::Panicked(message), &[]);
    }));
}

/// 发一条、等一条回答。`None`：没有主程序（测试）。主程序那边断了就没法继续，直接退出：它会把这次
/// 请求当失败。
pub(crate) fn ask(message: &WorkerMessage) -> Option<Received<ParentMessage>> {
    let socket = SOCKET.get()?;
    match send_blocking(*socket, message, &[]).and_then(|()| recv_blocking(*socket)) {
        Ok(Some(answer)) => Some(answer),
        _ => std::process::exit(4),
    }
}
