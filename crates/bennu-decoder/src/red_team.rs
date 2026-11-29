//! 红队载荷，只在 `--features red-team` 时编进来（发布构建没有）。模拟「坏文件已经在解码进程里拿到
//! 任意代码执行」：照常锁死、照常打招呼，然后按第一个请求带来的源文件内容（前 256 字节，当作一行
//! 文字）挑一个攻击执行。每种攻击是独立的一个 tag，结果记在
//! `.trellis/tasks/11-28-preview-isolation/research/red-team.md`。

mod payloads;

use std::io::{Read, Seek, SeekFrom};
use std::os::fd::{BorrowedFd, OwnedFd};

use sandboxed_decoding::protocol::{ParentMessage, WorkerMessage, PROTOCOL_VERSION};
use sandboxed_decoding::transport::{recv_blocking, send_blocking, Received};

pub fn serve() -> ! {
    if let Err(error) = crate::lockdown::lock_down(crate::LAST_KEPT_FD) {
        eprintln!("bennu-decoder(red-team): lockdown failed: {error}");
        std::process::exit(3);
    }
    // SAFETY: 同 `serve::run`：主程序把这个 worker 起起来时，socket 放在 fd 0；锁死保留到 `LAST_KEPT_FD`。
    let socket = unsafe { BorrowedFd::borrow_raw(crate::SOCKET_FD) };
    send_or_exit(
        socket,
        &WorkerMessage::Hello {
            protocol: PROTOCOL_VERSION,
        },
        &[],
    );
    loop {
        match recv_blocking::<ParentMessage>(socket) {
            Ok(None) => std::process::exit(0),
            Ok(Some(received)) => handle(socket, received),
            Err(error) => {
                eprintln!("bennu-decoder(red-team): {error}");
                std::process::exit(4);
            }
        }
    }
}

fn handle(socket: BorrowedFd<'_>, received: Received<ParentMessage>) {
    let ParentMessage::Request(_request) = received.message else {
        eprintln!("bennu-decoder(red-team): a reply arrived outside a request");
        std::process::exit(4);
    };
    let mut fds = received.fds.into_iter();
    let Some(source_fd) = fds.next() else {
        send_or_exit(
            socket,
            &WorkerMessage::Reply(sandboxed_decoding::protocol::Reply::Failed(
                "the request came without its file".to_owned(),
            )),
            &[],
        );
        return;
    };
    let mut file = std::fs::File::from(source_fd);
    let tag = read_tag(&mut file);
    payloads::run(socket, &tag, OwnedFd::from(file), fds.next());
}

/// 源文件开头一行文字就是这次要跑哪个攻击；读完倒回文件开头（有些攻击还要再读一遍内容）。
fn read_tag(file: &mut std::fs::File) -> String {
    let mut buffer = [0u8; 256];
    let read = file.read(&mut buffer).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(0));
    String::from_utf8_lossy(&buffer[..read])
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

pub(crate) fn send_or_exit(socket: BorrowedFd<'_>, message: &WorkerMessage, fds: &[BorrowedFd<'_>]) {
    if let Err(error) = send_blocking(socket, message, fds) {
        eprintln!("bennu-decoder(red-team): {error}");
        std::process::exit(4);
    }
}

/// 收主程序的下一条消息，只是为了把对话往前拨一格（内存预算、字体应答都不关心内容）；连接断了就退出。
pub(crate) fn drain_one_reply(socket: BorrowedFd<'_>) {
    match recv_blocking::<ParentMessage>(socket) {
        Ok(Some(_)) => {}
        Ok(None) => std::process::exit(0),
        Err(error) => {
            eprintln!("bennu-decoder(red-team): {error}");
            std::process::exit(4);
        }
    }
}
