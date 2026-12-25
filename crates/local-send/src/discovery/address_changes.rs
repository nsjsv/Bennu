//! 本机 IPv4 地址变了（连上 Wi-Fi、换了 IP、插拔网线、开关 VPN）时醒一次：订阅内核
//! rtnetlink 的地址通知，不轮询。报文不解析，只当「变了」的信号，醒来后照常枚举接口。

use std::io::{self, Read};

use futures_util::stream::{self, BoxStream, StreamExt};
use tokio::io::unix::AsyncFd;

/// 每次地址变化给一个 `()`；同一阵里排着的通知（DHCP 一次给地址又换路由）只算一次。
/// 读出错时流结束，之后不再醒。
pub(super) fn address_changes() -> io::Result<BoxStream<'static, ()>> {
    // SAFETY: `AsyncFd` 拥有这个 socket，注册着的时候它一直开着。
    let socket = unsafe { AsyncFd::register(subscribe()?) }?;
    Ok(stream::unfold(socket, |socket| async move {
        match next_change(&socket).await {
            Ok(()) => Some(((), socket)),
            Err(error) => {
                tracing::debug!(event = "localsend_address_watch_failed", %error, "address change notifications stopped");
                None
            }
        }
    })
    .boxed())
}

fn subscribe() -> io::Result<socket2::Socket> {
    let socket = socket2::Socket::new(
        socket2::Domain::from(libc::AF_NETLINK),
        socket2::Type::RAW,
        Some(socket2::Protocol::from(libc::NETLINK_ROUTE)),
    )?;
    let mut storage = socket2::SockAddrStorage::zeroed();
    // SAFETY: sockaddr_nl 是本平台的套接字地址类型；全零再填上族和组就是合法地址
    // （端口号 0 由内核分配），长度如实给出。
    let address = unsafe {
        let netlink = storage.view_as::<libc::sockaddr_nl>();
        netlink.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        netlink.nl_groups = libc::RTMGRP_IPV4_IFADDR as u32;
        socket2::SockAddr::new(
            storage,
            size_of::<libc::sockaddr_nl>() as socket2::socklen_t,
        )
    };
    socket.bind(&address)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

async fn next_change(socket: &AsyncFd<socket2::Socket>) -> io::Result<()> {
    let mut buffer = [0u8; 8192];
    loop {
        let mut ready = socket.readable().await?;
        let mut changed = false;
        loop {
            match ready.try_io(|socket| socket.get_ref().read(&mut buffer)) {
                Ok(Ok(_)) => changed = true,
                // 通知来得太多、内核丢了一些：照样是变了。
                Ok(Err(error)) if error.raw_os_error() == Some(libc::ENOBUFS) => changed = true,
                Ok(Err(error)) => return Err(error),
                Err(_would_block) => break,
            }
        }
        if changed {
            return Ok(());
        }
    }
}
