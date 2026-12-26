use std::sync::Arc;

use futures::SinkExt;

use crate::app::archive_member_password::ArchiveMemberPasswordAction;
use crate::app::finished_operation::FinishedOperation;
use crate::model::Message;
use file_operations::{
    run_file_operation, FileOperationEvent, RunningFileOperation, FILE_OPERATION_EVENT_CAPACITY,
};

/// 驱动者是 `Task::stream`:一次性托付给执行器跑到流结束,不进订阅 hash 名册,
/// 不会被 subscription() 重评估静默回收。它要么发出 `FileOperationFinished`,要么整个进程
/// 没了(release 是 panic = "abort"),所以不需要另外检测它死没死。
pub(crate) fn file_operation_driver_task(task: RunningFileOperation) -> crate::task::Task<Message> {
    crate::task::Task::stream(bennu_ui_types::stream::channel(
        FILE_OPERATION_EVENT_CAPACITY,
        async move |mut output| {
            let task_id = task.id;
            let operation = Arc::clone(&task.operation);
            let (events, mut received) = tokio::sync::mpsc::channel(FILE_OPERATION_EVENT_CAPACITY);
            // 转发与执行并行:界面不取走时事件通道填满,执行器随之停在发送上。
            // 执行器返回即关闭发送端,转发读空余下事件后结束,终态因此总排在事件之后。
            let forward_events = async {
                while let Some(event) = received.recv().await {
                    let _ = output.send(file_operation_event_message(event)).await;
                }
            };
            let (completion, ()) = tokio::join!(run_file_operation(task, events), forward_events);
            for migrations in completion.unannounced_migrations() {
                let _ = output.send(Message::PathsMigrated(migrations)).await;
            }
            let finished = FinishedOperation::new(operation, completion);
            let _ = output
                .send(Message::FileOperationFinished(task_id, Box::new(finished)))
                .await;
        },
    ))
}

fn file_operation_event_message(event: FileOperationEvent) -> Message {
    match event {
        FileOperationEvent::Progressed { task_id, update } => {
            Message::FileOperationProgressed(task_id, update)
        }
        FileOperationEvent::IncomingChanged { task_id, changes } => {
            Message::FileOperationIncomingChanged { task_id, changes }
        }
        FileOperationEvent::Scanned {
            task_id,
            scanned_items,
        } => Message::FileOperationScanned {
            task_id,
            scanned_items,
        },
        FileOperationEvent::Flushing { task_id } => Message::FileOperationFlushing(task_id),
        FileOperationEvent::MovesRenamed { moves, .. } => {
            Message::FileOperationMovesRenamed { moves }
        }
        FileOperationEvent::SpaceShortage { task_id, shortage } => {
            Message::FileOperationSpaceShortage { task_id, shortage }
        }
        FileOperationEvent::ArchiveMemberPasswordRequested {
            sources,
            destination,
            invalid_retry,
        } => Message::ArchiveMemberPasswordRequested {
            action: ArchiveMemberPasswordAction::Extract {
                sources,
                destination,
            },
            invalid_retry,
        },
    }
}
