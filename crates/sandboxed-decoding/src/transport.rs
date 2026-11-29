//! 一条消息 = 一个 SEQPACKET 数据报：第一个字节说 JSON 在哪，后面跟着 SCM_RIGHTS 带的 fd。
//! JSON 超过一个数据报时放进最后一个 fd（加了封条的 memfd）。两边共用：worker 阻塞收发，主程序在
//! `AsyncFd` 上收发（`pool`）。

use std::io::{IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::io::Errno;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::memfd::{read_sealed, sealed_memfd};
use crate::ProtocolError;

/// 一个数据报最多这么大；更大的 JSON 放进 memfd。
pub const MAX_DATAGRAM_BYTES: usize = 64 * 1024;
/// 放进 memfd 的 JSON 最多这么大（SQLite 一页结果、图片信息都远小于它）。
pub const MAX_SPILLED_JSON_BYTES: u64 = 16 << 20;
/// 一条消息带的 fd 最多这么多（不算放 JSON 的那个）：切块请求带源文件和切块文件，转换结果带像素、
/// EXIF、ICC。
pub const MAX_MESSAGE_FDS: usize = 3;

const INLINE: u8 = 0;
const SPILLED: u8 = 1;

pub struct Received<T> {
    pub message: T,
    pub fds: Vec<OwnedFd>,
}

/// 编好要发的一条：数据报的字节，JSON 放不下时另有一个 memfd 跟在 fd 最后。
pub(crate) struct Encoded {
    datagram: Vec<u8>,
    spilled: Option<OwnedFd>,
}

pub(crate) fn encode<T: Serialize>(message: &T) -> Result<Encoded, ProtocolError> {
    let json =
        serde_json::to_vec(message).map_err(|error| ProtocolError::new(error.to_string()))?;
    if json.len() < MAX_DATAGRAM_BYTES {
        let mut datagram = Vec::with_capacity(json.len() + 1);
        datagram.push(INLINE);
        datagram.extend_from_slice(&json);
        return Ok(Encoded {
            datagram,
            spilled: None,
        });
    }
    if json.len() as u64 > MAX_SPILLED_JSON_BYTES {
        return Err(ProtocolError::new("message is too large"));
    }
    let spilled = sealed_memfd(&json).map_err(|error| ProtocolError::new(error.to_string()))?;
    Ok(Encoded {
        datagram: vec![SPILLED],
        spilled: Some(spilled),
    })
}

/// 发一条；非阻塞 socket 上可能返回 `EAGAIN`，由调用方等可写后重来。
pub(crate) fn send_encoded(
    socket: BorrowedFd<'_>,
    encoded: &Encoded,
    fds: &[BorrowedFd<'_>],
) -> rustix::io::Result<()> {
    let mut all_fds: Vec<BorrowedFd<'_>> = fds.to_vec();
    if let Some(spilled) = &encoded.spilled {
        all_fds.push(spilled.as_fd());
    }
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MAX_MESSAGE_FDS + 1))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !all_fds.is_empty() && !control.push(SendAncillaryMessage::ScmRights(&all_fds)) {
        return Err(Errno::INVAL);
    }
    let sent = rustix::net::sendmsg(
        socket,
        &[IoSlice::new(&encoded.datagram)],
        &mut control,
        SendFlags::NOSIGNAL,
    )?;
    if sent != encoded.datagram.len() {
        // SEQPACKET 要么整条发出去要么失败；对不上说明 socket 类型错了。
        return Err(Errno::MSGSIZE);
    }
    Ok(())
}

/// 收一条的原始部分。`Ok(None)`：对方关了。fd 一律 `CLOEXEC`；带了太多 fd、数据报被截断都算错。
pub(crate) fn recv_raw(
    socket: BorrowedFd<'_>,
    buffer: &mut [u8],
) -> Result<Option<(usize, Vec<OwnedFd>)>, RecvError> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MAX_MESSAGE_FDS + 1))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let received = rustix::net::recvmsg(
        socket,
        &mut [IoSliceMut::new(buffer)],
        &mut control,
        RecvFlags::CMSG_CLOEXEC,
    )
    .map_err(RecvError::Io)?;
    let mut fds = Vec::new();
    for message in control.drain() {
        if let RecvAncillaryMessage::ScmRights(rights) = message {
            fds.extend(rights);
        }
    }
    if received
        .flags
        .intersects(ReturnFlags::TRUNC | ReturnFlags::CTRUNC)
    {
        return Err(RecvError::Protocol(ProtocolError::new(
            "message or its file descriptors were truncated",
        )));
    }
    if received.bytes == 0 && fds.is_empty() {
        return Ok(None);
    }
    Ok(Some((received.bytes, fds)))
}

pub(crate) enum RecvError {
    Io(Errno),
    Protocol(ProtocolError),
}

/// 把收到的原始部分解成消息：JSON 放在 memfd 里的，先验封条和大小再读。
pub(crate) fn decode<T: DeserializeOwned>(
    datagram: &[u8],
    mut fds: Vec<OwnedFd>,
) -> Result<Received<T>, ProtocolError> {
    let (&kind, rest) = datagram
        .split_first()
        .ok_or_else(|| ProtocolError::new("empty message"))?;
    let json = match kind {
        INLINE => rest.to_vec(),
        SPILLED if rest.is_empty() => {
            let spilled = fds
                .pop()
                .ok_or_else(|| ProtocolError::new("spilled message without its memfd"))?;
            read_sealed(spilled, MAX_SPILLED_JSON_BYTES)?
        }
        _ => return Err(ProtocolError::new("unknown message framing")),
    };
    if fds.len() > MAX_MESSAGE_FDS {
        return Err(ProtocolError::new("too many file descriptors"));
    }
    let message =
        serde_json::from_slice(&json).map_err(|error| ProtocolError::new(error.to_string()))?;
    Ok(Received { message, fds })
}

/// worker 一侧：阻塞地发一条。
pub fn send_blocking<T: Serialize>(
    socket: BorrowedFd<'_>,
    message: &T,
    fds: &[BorrowedFd<'_>],
) -> Result<(), ProtocolError> {
    let encoded = encode(message)?;
    loop {
        match send_encoded(socket, &encoded, fds) {
            Ok(()) => return Ok(()),
            Err(Errno::INTR) => continue,
            Err(error) => return Err(ProtocolError::new(error.to_string())),
        }
    }
}

/// worker 一侧：阻塞地收一条；`Ok(None)` 表示主程序关了 socket，该退出了。
pub fn recv_blocking<T: DeserializeOwned>(
    socket: BorrowedFd<'_>,
) -> Result<Option<Received<T>>, ProtocolError> {
    let mut buffer = vec![0; MAX_DATAGRAM_BYTES];
    loop {
        match recv_raw(socket, &mut buffer) {
            Ok(None) => return Ok(None),
            Ok(Some((length, fds))) => return decode(&buffer[..length], fds).map(Some),
            Err(RecvError::Io(Errno::INTR)) => continue,
            Err(RecvError::Io(error)) => return Err(ProtocolError::new(error.to_string())),
            Err(RecvError::Protocol(error)) => return Err(error),
        }
    }
}
