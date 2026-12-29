//! 系统报的读写错误说成人话。

use std::io::{Error, ErrorKind};

use crate::{current_language, tr_in, UiLanguage};

/// 常碰到的写成一句话；别的照系统的原话。
pub fn io_error_text(error: &Error) -> String {
    io_error_text_in(error, current_language())
}

pub fn io_error_text_in(error: &Error, language: UiLanguage) -> String {
    // 标准库没给分类的，按系统的错误号认。
    const INPUT_OUTPUT: i32 = 5;
    const NO_SUCH_DEVICE: [i32; 2] = [6, 19];

    match error.kind() {
        ErrorKind::NotFound => tr_in!(language, "it is no longer there"),
        ErrorKind::PermissionDenied => tr_in!(language, "no permission"),
        ErrorKind::ReadOnlyFilesystem => tr_in!(language, "this disk is read-only"),
        ErrorKind::StorageFull => tr_in!(language, "the disk is full"),
        ErrorKind::QuotaExceeded => tr_in!(language, "your disk quota is used up"),
        ErrorKind::FileTooLarge => {
            tr_in!(language, "this disk cannot hold a file this large")
        }
        ErrorKind::InvalidFilename => tr_in!(language, "the name is too long"),
        ErrorKind::AlreadyExists => tr_in!(language, "there is already one with this name"),
        ErrorKind::IsADirectory => tr_in!(language, "it is a folder"),
        ErrorKind::NotADirectory => tr_in!(language, "part of its path is not a folder"),
        ErrorKind::DirectoryNotEmpty => tr_in!(language, "the folder is not empty"),
        ErrorKind::ResourceBusy | ErrorKind::ExecutableFileBusy => {
            tr_in!(language, "a program is using it")
        }
        ErrorKind::TimedOut => tr_in!(language, "it took too long to answer"),
        ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable | ErrorKind::NotConnected => {
            tr_in!(language, "the connection is gone")
        }
        _ => match error.raw_os_error() {
            Some(INPUT_OUTPUT) => tr_in!(language, "the disk reported a read or write error"),
            Some(code) if NO_SUCH_DEVICE.contains(&code) => {
                tr_in!(language, "the disk is gone")
            }
            _ => error.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_disk_errors_are_said_plainly_and_others_keep_the_system_text() {
        let said = |code| io_error_text_in(&Error::from_raw_os_error(code), UiLanguage::Chinese);
        // EACCES、ENOSPC、EROFS、EFBIG（FAT32 上超过 4 GB）、EIO。
        assert_eq!(
            [13, 28, 30, 27, 5].map(said),
            [
                "没有权限",
                "盘满了",
                "这个盘是只读的",
                "这个盘放不下这么大的单个文件",
                "盘报了读写错误",
            ]
        );
        assert_eq!(said(71), Error::from_raw_os_error(71).to_string());
    }
}
