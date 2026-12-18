//! 任务面板里 LocalSend 收发的一行：与文件任务同一种卡片，标题和小图标按钮（取消、清除）一行、
//! 进度条、「状态 · 已传 / 总量 · 速度 · 第几个」，结束后列出没成的文件。

use iced::widget::{column, container, row, Svg};
use iced::{Alignment, Element, Length};

use crate::app::transfer::{
    DirectSendFailure, DirectSendPhase, DirectSendState, ReceivePhase, ReceiveTask, TransferKind,
    TransferMessage, TransferTask, TransferTasks,
};
use crate::appearance::{error_notification_style, path_suggestion_item_style};
use crate::formatting::{format_file_size, format_middle_ellipsized_text};
use crate::model::Message;
use crate::operation_queue_view::{task_controls_row, TaskControl};
use bennu_preview::operation_progress::active_indeterminate_track_handle;
use bennu_preview::panel_text::readable_text;
use bennu_theme::controls::progress_bar;
use bennu_theme::icons::IconSymbol;
use bennu_theme::typography::CAPTION_SIZE;

const TITLE_ITEM_MAX_CHARS: usize = 24;
const FAILURE_MAX_CHARS: usize = 80;
/// 失败的文件最多列几行：多了只说还有几个。
const FAILURES_SHOWN: usize = 5;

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

pub(crate) fn transfer_task_row<'a>(
    tasks: &TransferTasks,
    task: &'a TransferTask,
    animation_frame: u8,
) -> Element<'a, Message> {
    let fraction = tasks.fraction(task);
    let TransferLines {
        title,
        detail,
        failures,
    } = transfer_lines(task, fraction);
    let header = row![
        readable_text(title).width(Length::Fill),
        task_controls_row(transfer_controls(task))
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let mut body = column![header].spacing(4).width(Length::Fill);
    if !task.is_terminal() {
        let progress: Element<'_, Message> = match fraction {
            Some(fraction) => progress_bar(0.0..=1.0, fraction)
                .girth(Length::Fixed(3.0))
                .into(),
            None => Svg::new(active_indeterminate_track_handle(animation_frame))
                .width(Length::Fill)
                .height(Length::Fixed(4.0))
                .into(),
        };
        body = body.push(progress);
    }
    body = body.push(readable_text(detail).size(CAPTION_SIZE).width(Length::Fill));
    for failure in failures {
        body = body.push(
            readable_text(failure)
                .size(CAPTION_SIZE)
                .width(Length::Fill),
        );
    }
    let item = container(body).padding([6, 8]).width(Length::Fill);
    if task.is_failed() {
        item.style(error_notification_style).into()
    } else {
        item.style(path_suggestion_item_style).into()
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
        DirectSendPhase::Finished { sent, failed, .. } => (
            if failed.is_empty() {
                tr!("Completed")
            } else {
                tr!("Failed")
            },
            Some(tr!("%1 sent, %2 failed", sent, failed.len())),
            failure_lines(
                failed
                    .iter()
                    .map(|failure| (failure.file_name.as_str(), failure.reason.as_str())),
            ),
        ),
        DirectSendPhase::Failed(failure) => (
            tr!("Failed"),
            Some(match failure {
                DirectSendFailure::Declined => tr!("The device declined."),
                DirectSendFailure::TooManyPinAttempts => tr!(
                    "Too many wrong PINs. The device no longer accepts files from this computer for now."
                ),
                DirectSendFailure::NothingToSend => {
                    tr!("Nothing to send. Empty folders cannot be sent.")
                }
                DirectSendFailure::Other(reason) => reason.clone(),
            }),
            Vec::new(),
        ),
    };
    (title, status, detail, failures)
}

fn receive_lines(receive: &ReceiveTask) -> Lines {
    let first = receive
        .files
        .first()
        .map(|file| file.file_name.clone())
        .unwrap_or_default();
    let title = with_items(
        tr!("Receive from %1", receive.sender),
        &first,
        receive.files.len(),
    );
    let (status, detail, failures) = match &receive.phase {
        ReceivePhase::Receiving => {
            let mut parts = vec![format!(
                "{} / {}",
                format_file_size(receive.bytes_done()),
                format_file_size(receive.bytes_total())
            )];
            if receive.speed.bytes_per_second > 0 {
                parts.push(tr!(
                    "%1/s",
                    format_file_size(receive.speed.bytes_per_second)
                ));
            }
            parts.push(tr!(
                "%1 of %2 files",
                receive.files_done(),
                receive.files.len()
            ));
            (tr!("Receiving"), Some(parts.join(" · ")), Vec::new())
        }
        ReceivePhase::Canceling => (tr!("Canceling"), None, Vec::new()),
        ReceivePhase::Canceled { saved } => (
            tr!("Canceled"),
            Some(tr!("%1 file(s) kept", saved)),
            Vec::new(),
        ),
        ReceivePhase::Finished { saved, failed } => (
            if failed.is_empty() {
                tr!("Completed")
            } else {
                tr!("Failed")
            },
            Some(tr!("%1 received, %2 failed", saved, failed.len())),
            failure_lines(
                failed
                    .iter()
                    .map(|(name, reason)| (name.as_str(), reason.as_str())),
            ),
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

/// 文件名 + 英文原因（与日志一致）；多了只说还有几个。
fn failure_lines<'a>(failures: impl ExactSizeIterator<Item = (&'a str, &'a str)>) -> Vec<String> {
    let total = failures.len();
    let mut lines: Vec<String> = failures
        .take(FAILURES_SHOWN)
        .map(|(name, reason)| {
            format_middle_ellipsized_text(&format!("{name}  {reason}"), FAILURE_MAX_CHARS)
        })
        .collect();
    if total > FAILURES_SHOWN {
        lines.push(tr!("and %1 more", total - FAILURES_SHOWN));
    }
    lines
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
