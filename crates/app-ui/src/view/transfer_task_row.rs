//! 任务面板里 LocalSend 收发的一行：与文件任务同一种卡片，标题和小图标按钮（取消、清除）一行、
//! 进度条、「状态 · 已传 / 总量 · 速度 · 第几个」，结束后列出没成的文件。


use crate::app::transfer::{
    failed_file_lines, DirectSendPhase, DirectSendState, ReceivePhase, ReceiveTask, TransferKind,
    TransferMessage, TransferTask,
};
use crate::formatting::{format_file_size, format_middle_ellipsized_text};
use crate::model::Message;
use crate::operation_queue_view::{TaskControl};
use bennu_theme::icons::IconSymbol;

const TITLE_ITEM_MAX_CHARS: usize = 24;
const FAILURE_MAX_CHARS: usize = 80;

/// 一行里的字：标题、进度条下面那一行（状态和进度）、没成的文件。
pub(crate) struct TransferLines {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) failures: Vec<String>,
}

pub(crate) fn transfer_lines(task: &TransferTask, fraction: Option<f32>) -> TransferLines {
    let (title, status, detail, failures) = match &task.kind {
        TransferKind::Send(send) => send_lines(send, fraction),
        TransferKind::Receive(receive) => receive_lines(receive),
    };
    // 和文件任务一样，状态和进度在进度条下面同一行。
    let detail = match detail {
        Some(detail) => format!("{status} · {detail}"),
        None => status,
    };
    TransferLines {
        title,
        detail,
        failures,
    }
}

type Lines = (String, String, Option<String>, Vec<String>);

fn send_lines(send: &DirectSendState, fraction: Option<f32>) -> Lines {
    // 设备名、文件名是用户内容，不做本地化。
    let title = with_items(
        tr!("Send to %1", send.target.alias),
        &send.first_item,
        send.item_count,
    );
    let progress = || {
        let mut parts = vec![format!(
            "{} / {}",
            format_file_size(send.bytes_done),
            format_file_size(send.bytes_total)
        )];
        if send.speed.bytes_per_second > 0 {
            parts.push(tr!("%1/s", format_file_size(send.speed.bytes_per_second)));
        }
        parts.push(tr!(
            "file %1 of %2",
            // 协议层的序号从 0 开始。
            send.file_index + 1,
            send.total_files
        ));
        parts.join(" · ")
    };
    let (status, detail, failures) = match &send.phase {
        DirectSendPhase::Checking => (
            tr!("Verifying"),
            Some(tr!(
                "Checking files %1%",
                (fraction.unwrap_or(0.0) * 100.0) as u64
            )),
            Vec::new(),
        ),
        DirectSendPhase::Sending if send.bytes_total == 0 => (
            tr!("Waiting"),
            Some(tr!("Waiting for the device to accept...")),
            Vec::new(),
        ),
        DirectSendPhase::Sending => (tr!("Sending"), Some(progress()), Vec::new()),
        DirectSendPhase::NeedsPin { .. } => (
            tr!("Needs PIN"),
            Some(tr!("Enter the PIN in the LocalSend window.")),
            Vec::new(),
        ),
        DirectSendPhase::Canceling => (tr!("Canceling"), None, Vec::new()),
        DirectSendPhase::Canceled => (tr!("Canceled"), None, Vec::new()),
        DirectSendPhase::Finished { sent, failed, .. } if failed.is_empty() => {
            (tr!("Completed"), Some(tr!("%1 sent", sent)), Vec::new())
        }
        DirectSendPhase::Finished { sent, failed, .. } => (
            tr!("Failed"),
            Some(tr!("%1 sent, %2 failed", sent, failed.len())),
            failed_file_lines(failed, FAILURE_MAX_CHARS),
        ),
        DirectSendPhase::Failed(failure) => (tr!("Failed"), Some(failure.message()), Vec::new()),
    };
    (title, status, detail, failures)
}

fn receive_lines(receive: &ReceiveTask) -> Lines {
    let title = with_items(
        tr!("Receive from %1", receive.sender),
        &receive.first_file,
        receive.file_count(),
    );
    let (status, detail, failures) = match &receive.phase {
        ReceivePhase::Receiving => {
            let mut parts = vec![format!(
                "{} / {}",
                format_file_size(receive.bytes_done),
                format_file_size(receive.bytes_total)
            )];
            if receive.speed.bytes_per_second > 0 {
                parts.push(tr!(
                    "%1/s",
                    format_file_size(receive.speed.bytes_per_second)
                ));
            }
            parts.push(tr!(
                "%1 of %2 files",
                receive.files_done,
                receive.file_count()
            ));
            (tr!("Receiving"), Some(parts.join(" · ")), Vec::new())
        }
        ReceivePhase::Canceling => (tr!("Canceling"), None, Vec::new()),
        ReceivePhase::Canceled { saved } => (
            tr!("Canceled"),
            Some(tr!("%1 file(s) kept", saved)),
            Vec::new(),
        ),
        ReceivePhase::Finished { saved, failed } if failed.is_empty() => {
            (tr!("Completed"), Some(tr!("%1 received", saved)), Vec::new())
        }
        ReceivePhase::Finished { saved, failed } => (
            tr!("Failed"),
            Some(tr!("%1 received, %2 failed", saved, failed.len())),
            failed_file_lines(failed, FAILURE_MAX_CHARS),
        ),
    };
    (title, status, detail, failures)
}

/// "发送到 小米手机 - 照片 (+3)"：同文件任务的标题写法。
fn with_items(action: String, first: &str, count: usize) -> String {
    if first.is_empty() {
        return action;
    }
    let first = format_middle_ellipsized_text(first, TITLE_ITEM_MAX_CHARS);
    match count.saturating_sub(1) {
        0 => format!("{action} - {first}"),
        more => format!("{action} - {first} (+{more})"),
    }
}

/// 取消（在收发时）、清除（结束后）。
pub(crate) fn transfer_controls(task: &TransferTask) -> Vec<TaskControl> {
    let mut controls = Vec::new();
    let can_cancel = match &task.kind {
        TransferKind::Send(send) => matches!(
            send.phase,
            DirectSendPhase::Checking | DirectSendPhase::Sending | DirectSendPhase::NeedsPin { .. }
        ),
        TransferKind::Receive(receive) => receive.phase == ReceivePhase::Receiving,
    };
    if can_cancel {
        controls.push(TaskControl {
            icon: IconSymbol::Close,
            label: tr!("Cancel"),
            message: Message::Transfer(TransferMessage::TaskCancelRequested(task.id)),
        });
    }
    if task.is_terminal() {
        controls.push(TaskControl {
            icon: IconSymbol::Close,
            label: tr!("Clear"),
            message: Message::Transfer(TransferMessage::TaskClearRequested(task.id)),
        });
    }
    controls
}
