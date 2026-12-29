//! 没传成的原因怎么跟用户说：连接错误的原话是一长串带网址和令牌的英文，只进日志。

use local_send::{FileFailure, TransferFailure};

use crate::formatting::format_middle_ellipsized_text;

pub(crate) fn transfer_failure_message(failure: &TransferFailure) -> String {
    match failure {
        TransferFailure::Unreachable(_) => {
            tr!("Could not connect. Is LocalSend open on that device?")
        }
        TransferFailure::AnotherDevice(_) => tr!("Another device is using that address now"),
        TransferFailure::ConnectionLost(_) => tr!("The connection was lost"),
        TransferFailure::Silent => tr!("The other device stopped responding"),
        TransferFailure::Refused(status) => {
            tr!("The other device reported an error (HTTP %1)", status)
        }
        TransferFailure::NotTaken => tr!("The device did not take this file"),
        TransferFailure::ChecksumMismatch => tr!("What arrived does not match the original"),
        TransferFailure::SizeMismatch(_) => tr!("The size is not what the sender said"),
        TransferFailure::InvalidFileName => tr!("The file name cannot be used"),
        TransferFailure::NotAFile => tr!("Not a regular file"),
        TransferFailure::LocalFile(reason) => reason.clone(),
    }
}

/// 失败的文件最多列几行：多了只说还有几个。
const FAILURES_SHOWN: usize = 5;

/// 没传成的文件，一行一个：名字和原因。
pub(crate) fn failed_file_lines(failures: &[FileFailure], max_chars: usize) -> Vec<String> {
    let mut lines: Vec<String> = failures
        .iter()
        .take(FAILURES_SHOWN)
        .map(|failure| {
            let reason = transfer_failure_message(&failure.reason);
            format_middle_ellipsized_text(&format!("{}  {reason}", failure.file_name), max_chars)
        })
        .collect();
    if failures.len() > FAILURES_SHOWN {
        lines.push(tr!("and %1 more", failures.len() - FAILURES_SHOWN));
    }
    lines
}
