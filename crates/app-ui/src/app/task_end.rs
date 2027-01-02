//! 队列任务结束的唯一收口：完成、失败、取消都从这里
//! 交给任务的主人：撤销重放的交给重放（它可能接着放下一项），动作里的交给那次运行
//! （它可能接着做下一步），其余的是用户直接做的，记成普通历史。

use crate::task::Task;

use super::FileBrowser;
use crate::model::Message;
use crate::operation_history::{HistoryDirection, ReplayAdvance, ReplayWork, TaskEnd};
use file_operations::{
    FileOperationCompletion, FileOperationOutcome, FileOperationTerminalStatus, QueuedFileOperation,
};

/// 一个队列任务是谁放进来的。只有用户直接做的才有完成后的界面收尾（进入重命名、选中副本、
/// 弹各自的完成通知）；重放和动作的任务由它们自己收尾。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TaskOwner {
    User,
    HistoryReplay,
    Action,
}

impl FileBrowser {
    pub(super) fn task_owner(&self, task_id: u64) -> TaskOwner {
        if self.operation_history.is_replaying(task_id) {
            TaskOwner::HistoryReplay
        } else if self.action_runs.owns(task_id) {
            TaskOwner::Action
        } else {
            TaskOwner::User
        }
    }

    /// 动作里的各步不发自己的通知，整个动作结束时由动作发。要在 [`Self::accept_finished_task`] 之前问：之后动作
    /// 就不再等这个任务了，认不出是它的。
    pub(super) fn finished_task_notification(
        &self,
        task_id: u64,
        operation: &QueuedFileOperation,
        terminal_status: FileOperationTerminalStatus,
        completion: &FileOperationCompletion,
    ) -> Task<Message> {
        match self.task_owner(task_id) {
            TaskOwner::Action => Task::none(),
            TaskOwner::User | TaskOwner::HistoryReplay => {
                self.file_operation_notification_command(operation, terminal_status, completion)
            }
        }
    }

    pub(super) fn accept_finished_task(
        &mut self,
        task_id: u64,
        completion: FileOperationCompletion,
    ) -> Task<Message> {
        let end = match completion {
            FileOperationCompletion::Succeeded(outcome) => TaskEnd::Completed(outcome),
            FileOperationCompletion::Canceled(partial) => TaskEnd::Canceled(partial),
            FileOperationCompletion::Failed {
                error,
                partial_outcome,
            } => TaskEnd::Failed {
                partial: partial_outcome,
                error,
            },
            FileOperationCompletion::RenameRejected { reason, .. } => TaskEnd::Failed {
                partial: FileOperationOutcome::NoHistory,
                error: reason.message(self.active_language()),
            },
        };
        match self.task_owner(task_id) {
            TaskOwner::User => {
                match self.tag_names_changes.remove(&task_id) {
                    Some(names) => self.operation_history.record_tag_names(end, names),
                    None if self.operation_history.record(end) => self.offer_undo(),
                    // 后来的这件没做成：前一句还挂着，看着像是说它成了。
                    None => self.undo_offer = None,
                }
                Task::none()
            }
            TaskOwner::Action => self.accept_action_task_end(task_id, end),
            TaskOwner::HistoryReplay => {
                work_out_replay(self.operation_history.accept_replay_end(task_id, end))
            }
        }
    }

    pub(super) fn undo_file_operation(&mut self) -> Task<Message> {
        self.replay_history(HistoryDirection::Undo)
    }

    /// 任务面板里「撤回到这里」：连着撤 `count` 条（同按 `count` 次 Ctrl+Z；重放期间多按的
    /// 本来就排队），只能按顺序撤。
    pub(super) fn undo_file_operations(&mut self, count: usize) -> Task<Message> {
        Task::batch((0..count).map(|_| self.replay_history(HistoryDirection::Undo)))
    }

    /// 任务面板列的「做过的操作」：就是 Ctrl+Z 那一份撤销历史，最新的在前。
    pub(crate) fn undo_summaries(&self) -> Vec<String> {
        self.operation_history.undo_summaries()
    }

    pub(super) fn redo_file_operation(&mut self) -> Task<Message> {
        self.replay_history(HistoryDirection::Redo)
    }

    fn replay_history(&mut self, direction: HistoryDirection) -> Task<Message> {
        work_out_replay(self.operation_history.request(direction))
    }

    pub(super) fn accept_replay_advance(&mut self, advance: ReplayAdvance) -> Task<Message> {
        let renamed = match advance.tag_names() {
            Some((names, direction)) => self.replay_tag_names(names, direction),
            None => Task::none(),
        };
        let queue = &mut self.operation_queue;
        let next = self
            .operation_history
            .accept_replay_advance(advance, &mut |operation| queue.enqueue(operation));
        Task::batch([renamed, self.launch_ready_driver(), work_out_replay(next)])
    }
}

fn work_out_replay(work: Option<ReplayWork>) -> Task<Message> {
    let Some(work) = work else {
        return Task::none();
    };
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || work.carry_out())
                .await
                .expect("换算撤销记录不会崩")
        },
        |advance| Message::HistoryReplayAdvanced(Box::new(advance)),
    )
}
