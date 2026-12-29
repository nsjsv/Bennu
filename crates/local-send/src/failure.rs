//! 没传成的原因，收和发共用。

use crate::error::error_chain_text;

/// 为什么没传成。`Display` 是带底层原因的英文，进日志；给用户看的由界面按是哪一种来写。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransferFailure {
    /// 对方没开着，或不在同一个网里。
    #[error("cannot connect to the device: {0}")]
    Unreachable(String),
    /// 连上了，证书不是选的那台设备的：对方换了地址，原来的地址被别的设备占了。
    #[error("another device answered: {0}")]
    AnotherDevice(String),
    #[error("the connection was lost: {0}")]
    ConnectionLost(String),
    /// 连接没报断，但很久没有动静。
    #[error("the other device stopped responding")]
    Silent,
    /// 发给对方，对方回了错。
    #[error("the device answered with HTTP {0}")]
    Refused(u16),
    #[error("the device did not take this file")]
    NotTaken,
    #[error("the received file did not match its checksum")]
    ChecksumMismatch,
    #[error("the size is not the {0} bytes the sender announced")]
    SizeMismatch(u64),
    #[error("invalid file name")]
    InvalidFileName,
    #[error("not a regular file")]
    NotAFile,
    /// 这台电脑上的文件读不了、写不下，直接给用户看的原因（[`bennu_localization::io_error_text`]）。
    #[error("{0}")]
    LocalFile(String),
}

impl From<reqwest::Error> for TransferFailure {
    fn from(error: reqwest::Error) -> Self {
        let reason = error_chain_text(&error);
        if crate::outbound_tls::refused_the_certificate(&error) {
            Self::AnotherDevice(reason)
        } else if error.is_connect() {
            Self::Unreachable(reason)
        } else {
            Self::ConnectionLost(reason)
        }
    }
}

impl From<std::io::Error> for TransferFailure {
    fn from(error: std::io::Error) -> Self {
        Self::LocalFile(bennu_localization::io_error_text(&error))
    }
}

/// 一个没传成的文件：名字同发给对方的名字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFailure {
    pub file_name: String,
    pub reason: TransferFailure,
}
