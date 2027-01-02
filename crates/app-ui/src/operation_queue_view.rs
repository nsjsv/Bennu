use crate::app::transfer::{TransferTask, TransferTasks};
use crate::model::Message;
use bennu_theme::icons::IconSymbol;
use file_operations::{FileOperationQueue, FileOperationStatus, FileOperationTask};

/// 左下角那一条在不在、开着的列表收不收都看它，两边不会一个在一个不在。
pub(crate) fn task_list_is_empty(queue: &FileOperationQueue, transfers: &TransferTasks) -> bool {
    queue.task_count() == 0 && transfers.panel_tasks().next().is_none()
}

/// 面板里的一行：文件任务，或 LocalSend 收发（两边各记各的，按开始时间混排）。
pub(crate) enum PanelRow<'a> {
    File(&'a FileOperationTask),
    Transfer(&'a TransferTask),
}

impl PanelRow<'_> {
    fn started_at(&self) -> std::time::SystemTime {
        match self {
            Self::File(task) => task.enqueued_at,
            Self::Transfer(task) => task.started_at,
        }
    }

    pub(crate) fn is_terminal(&self) -> bool {
        match self {
            Self::File(task) => task.status.is_terminal(),
            Self::Transfer(task) => task.is_terminal(),
        }
    }

    pub(crate) fn is_failed(&self) -> bool {
        match self {
            Self::File(task) => task.status == FileOperationStatus::Failed,
            Self::Transfer(task) => task.is_failed(),
        }
    }
}

fn operation_queue_display_tasks(
    queue: &FileOperationQueue,
) -> impl Iterator<Item = &FileOperationTask> {
    queue.listed_tasks().rev()
}

/// 最新的在上面；同一时刻开始的保持各自原来的先后。
pub(crate) fn panel_rows<'a>(
    queue: &'a FileOperationQueue,
    transfers: &'a TransferTasks,
) -> Vec<PanelRow<'a>> {
    let mut rows: Vec<PanelRow<'a>> = operation_queue_display_tasks(queue)
        .map(PanelRow::File)
        .chain(transfers.panel_tasks().rev().map(PanelRow::Transfer))
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.started_at()));
    rows
}

/// 任务一行右边的一个小图标按钮：图标、悬停说的、按了发的。
pub(crate) struct TaskControl {
    pub(crate) icon: IconSymbol,
    pub(crate) label: String,
    pub(crate) message: Message,
}

/// 暂停 / 继续、取消（在做时），重试（失败了、能只做剩下的），清除（结束后）。
pub(crate) fn file_task_controls(task: &FileOperationTask) -> Vec<TaskControl> {
    let active = matches!(
        task.status,
        FileOperationStatus::Running | FileOperationStatus::Paused
    );
    let mut controls = Vec::new();
    if active && task.operation.supports_pause() {
        let (icon, label) = match task.status {
            FileOperationStatus::Paused => (IconSymbol::Play, tr!("Resume")),
            _ => (IconSymbol::Pause, tr!("Pause")),
        };
        controls.push(TaskControl {
            icon,
            label,
            message: Message::FileOperationPauseToggled(task.id),
        });
    }
    if active {
        controls.push(TaskControl {
            icon: IconSymbol::Close,
            label: tr!("Cancel"),
            message: Message::FileOperationCancelRequested(task.id),
        });
    }
    if task.retry.is_some() {
        controls.push(TaskControl {
            icon: IconSymbol::RotateCcw,
            label: tr!("Retry"),
            message: Message::FileOperationRetryRequested(task.id),
        });
    }
    if task.status.is_terminal() {
        controls.push(TaskControl {
            icon: IconSymbol::Close,
            label: tr!("Clear"),
            message: Message::FileOperationClearRequested(task.id),
        });
    }
    controls
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum QueueIndicatorRing {
    Hidden,
    Determinate {
        fraction: f32,
        tone: QueueIndicatorTone,
    },
    ActiveIndeterminate,
    PausedIndeterminate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueIndicatorTone {
    Active,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueIndicatorBadge {
    Hidden,
    Count(usize),
    /// 没看过的里有失败的；一共几个没看过。
    Error(usize),
    Warning,
    Paused,
}

pub(crate) fn queue_indicator_ring(
    queue: &FileOperationQueue,
    transfers: &TransferTasks,
) -> QueueIndicatorRing {
    if let Some(fraction) = queue.indicator_progress() {
        return QueueIndicatorRing::Determinate {
            fraction,
            tone: if queue.active_work_is_paused() {
                QueueIndicatorTone::Paused
            } else {
                QueueIndicatorTone::Active
            },
        };
    }
    if queue.active_work_is_paused() {
        return QueueIndicatorRing::PausedIndeterminate;
    }
    // 文件任务没有确定进度时，进度环跟着 LocalSend 收发走。
    let working = queue.listed_tasks().any(|task| !task.status.is_terminal());
    if !working {
        if let Some(fraction) = transfers.active_fraction() {
            return QueueIndicatorRing::Determinate {
                fraction,
                tone: QueueIndicatorTone::Active,
            };
        }
    }
    if working || transfers.has_active() {
        QueueIndicatorRing::ActiveIndeterminate
    } else {
        QueueIndicatorRing::Hidden
    }
}

pub(crate) fn queue_indicator_badge(
    queue: &FileOperationQueue,
    transfers: &TransferTasks,
) -> QueueIndicatorBadge {
    let unread = (queue.unread_count() + transfers.unread_count()).min(99);
    if queue.has_unread_failed_task() || transfers.has_unread_failed() {
        QueueIndicatorBadge::Error(unread)
    } else if unread > 1 {
        QueueIndicatorBadge::Count(unread)
    } else if queue.has_unread_warning_task() {
        QueueIndicatorBadge::Warning
    } else if queue.active_work_is_paused() {
        QueueIndicatorBadge::Paused
    } else {
        QueueIndicatorBadge::Hidden
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_panel_displays_newest_first() {
        let mut queue = FileOperationQueue::new();
        let first_id = queue.enqueue(file_operations::QueuedFileOperation::CreateDirectory {
            parent: std::path::PathBuf::from("/first"),
        });
        let second_id = queue.enqueue(file_operations::QueuedFileOperation::CreateDirectory {
            parent: std::path::PathBuf::from("/second"),
        });

        let displayed_ids = operation_queue_display_tasks(&queue)
            .map(|task| task.id)
            .collect::<Vec<_>>();

        assert_eq!(displayed_ids, vec![second_id, first_id]);
    }

    #[test]
    fn localsend_rows_mix_with_file_tasks_newest_first() {
        let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
        let older = crate::app::transfer::tests::start_sending(&mut browser, "phone");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let file = browser.operation_queue.enqueue(
            file_operations::QueuedFileOperation::CreateDirectory {
                parent: std::path::PathBuf::from("/first"),
            },
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        let newer = crate::app::transfer::tests::start_sending(&mut browser, "tablet");

        let order: Vec<String> = panel_rows(&browser.operation_queue, &browser.transfer_tasks)
            .into_iter()
            .map(|row| match row {
                PanelRow::File(task) => format!("file {}", task.id),
                PanelRow::Transfer(task) => format!("transfer {}", task.id),
            })
            .collect();

        assert_eq!(
            order,
            [
                format!("transfer {newer}"),
                format!("file {file}"),
                format!("transfer {older}")
            ]
        );
        // 未读角标把两边加起来。
        assert_eq!(
            queue_indicator_badge(&browser.operation_queue, &browser.transfer_tasks),
            QueueIndicatorBadge::Count(3)
        );
    }

    #[test]
    fn a_failure_shows_however_many_other_tasks_are_unread() {
        let mut queue = FileOperationQueue::new();
        let transfers = TransferTasks::default();
        let create = || file_operations::QueuedFileOperation::CreateDirectory {
            parent: std::path::PathBuf::from("/first"),
        };
        let failing = queue.enqueue(create());
        queue.enqueue(create());
        assert_eq!(
            queue_indicator_badge(&queue, &transfers),
            QueueIndicatorBadge::Count(2)
        );
        queue.finish(
            failing,
            file_operations::FileOperationFinish::Failed(
                "no room".to_owned(),
                &file_operations::FileOperationOutcome::NoHistory,
            ),
        );
        assert_eq!(
            queue_indicator_badge(&queue, &transfers),
            QueueIndicatorBadge::Error(2)
        );
    }
}
