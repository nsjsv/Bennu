//! 撤销 / 重做历史。一条记录可以有多项：一次普通操作是一项，一个动作是它做过的各项。
//! 重放一条记录时一次只往队列里放一项，这一项结束了再放下一项；中途停下时，做完的和没做的
//! 各成一条，再按一次接着做剩下的。

use std::collections::VecDeque;

use file_operations::{FileOperationOutcome, QueuedFileOperation};

use crate::model::release_in_background;
use crate::tag_names::TagNamesChange;

mod item;
mod replay;
pub(crate) use item::FileOperationHistoryItem;
use replay::ReplayedItem;
pub(crate) use replay::{ReplayAdvance, ReplayWork};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryDirection {
    Undo,
    Redo,
}

/// 一个队列任务怎么结束的，带着它已经生效的部分。
#[derive(Debug, Clone)]
pub(crate) enum TaskEnd {
    Completed(FileOperationOutcome),
    Failed {
        partial: FileOperationOutcome,
        error: String,
    },
    Canceled(FileOperationOutcome),
}

impl TaskEnd {
    /// 停下前已经生效的部分；完成时就是结果。
    pub(crate) fn outcome(self) -> FileOperationOutcome {
        match self {
            Self::Completed(outcome)
            | Self::Failed {
                partial: outcome, ..
            }
            | Self::Canceled(outcome) => outcome,
        }
    }
}

/// 把一个操作放进任务队列。历史只通过它入队，拿到的任务 id 用来认它的结束。
pub(crate) type EnqueueOperation<'a> = dyn FnMut(QueuedFileOperation) -> u64 + 'a;

/// 一条撤销记录，项按执行的顺序排。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HistoryEntry {
    items: Vec<FileOperationHistoryItem>,
    /// 上次重放失败，一点都没做动（盘拔了，或者东西永久没了）。
    stuck: bool,
}

#[derive(Debug, Default)]
pub(crate) struct FileOperationHistory {
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    replay: Option<ReplayStage>,
    /// 重放进行中又按的撤销 / 重做，前一条结束后按顺序开始。
    requested: VecDeque<HistoryDirection>,
    /// 动过几次：记了一条、撤了、重做了都算。拿着旧的数就知道最上面那条已经不是当时的了。
    revision: u64,
}

/// 正在重放的那条走到哪了。
#[derive(Debug)]
enum ReplayStage {
    /// 后台在算下一项（[`ReplayWork`]）。
    WorkingOut,
    /// 这一项在队列里，等它结束。
    Queued {
        task_id: u64,
        replayed: Box<ReplayedItem>,
    },
}

impl FileOperationHistory {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 普通操作（不是重放）结束：做成的部分记成一条，返回记了没有。做完的操作即使没有可撤销的东西，
    /// 也让重做作废，因为文件已经变了；什么都没做成的停下不动历史。
    pub(crate) fn record(&mut self, end: TaskEnd) -> bool {
        let completed = matches!(end, TaskEnd::Completed(_));
        let items = FileOperationHistoryItem::from_outcome(end.outcome());
        let recorded = !items.is_empty();
        if completed || recorded {
            push_entry(&mut self.undo_stack, items);
            self.drop_redo();
        }
        recorded
    }

    /// 下一次撤销要撤的那一条的各项，和现在是第几次动（`revision` 没变，最上面就还是它）。
    pub(crate) fn latest(&self) -> (&[FileOperationHistoryItem], u64) {
        let items = self.undo_stack.last().map_or(&[][..], |entry| &entry.items);
        (items, self.revision)
    }

    /// 整支改标签的一次：设置里的名单已经换了，文件上改成了几个都算做过。
    pub(crate) fn record_tag_names(&mut self, end: TaskEnd, names: TagNamesChange) {
        let changes = match end.outcome() {
            FileOperationOutcome::TagsChanged { changes } => changes,
            _ => Vec::new(),
        };
        let names = Some(Box::new(names));
        let item = FileOperationHistoryItem::ChangeTags { changes, names };
        push_entry(&mut self.undo_stack, vec![item]);
        self.drop_redo();
    }

    /// 又做了一件新的：做过又撤掉的接不上了。
    fn drop_redo(&mut self) {
        self.revision += 1;
        release_in_background(std::mem::take(&mut self.redo_stack));
    }

    /// 一个动作结束：它做成的各步按执行顺序记成一条，一次撤销整个动作。
    pub(crate) fn record_action(&mut self, outcomes: Vec<FileOperationOutcome>) {
        if !outcomes.is_empty() {
            self.drop_redo();
        }
        let items = outcomes
            .into_iter()
            .flat_map(FileOperationHistoryItem::from_outcome)
            .collect::<Vec<_>>();
        push_entry(&mut self.undo_stack, items);
    }

    /// 能撤销的记录，最新的在前，每条一句话（一个动作的多步写第一步和一共几步）。
    pub(crate) fn undo_summaries(&self) -> Vec<String> {
        self.undo_stack
            .iter()
            .rev()
            .filter_map(|entry| {
                let left_behind = |item: &&FileOperationHistoryItem| {
                    matches!(item, FileOperationHistoryItem::LeftBehind { .. })
                };
                let steps = entry.items.iter().filter(|item| !left_behind(item)).count();
                let first = entry.items.first()?.summary();
                Some(match steps {
                    0 | 1 => first,
                    steps => tr!("%1 and %2 more steps", first, steps - 1),
                })
            })
            .collect()
    }

    /// 这一方向还有没有能重放的记录（工具栏的撤销、重做按钮据此变灰）。
    pub(crate) fn has_entries(&self, direction: HistoryDirection) -> bool {
        match direction {
            HistoryDirection::Undo => !self.undo_stack.is_empty(),
            HistoryDirection::Redo => !self.redo_stack.is_empty(),
        }
    }

    pub(crate) fn is_replaying(&self, task_id: u64) -> bool {
        matches!(&self.replay, Some(ReplayStage::Queued { task_id: queued, .. }) if *queued == task_id)
    }

    /// Ctrl+Z / Ctrl+Shift+Z。有重放在跑时排队，等它结束再做。
    #[must_use]
    pub(crate) fn request(&mut self, direction: HistoryDirection) -> Option<ReplayWork> {
        self.revision += 1;
        if self.replay.is_some() {
            self.requested.push_back(direction);
            return None;
        }
        self.start_replay(direction)
    }

    /// 重放的那一项（[`Self::is_replaying`]）结束了。
    #[must_use]
    pub(crate) fn accept_replay_end(&mut self, task_id: u64, end: TaskEnd) -> Option<ReplayWork> {
        let ours = |stage: &mut ReplayStage| matches!(stage, ReplayStage::Queued { task_id: queued, .. } if *queued == task_id);
        let Some(ReplayStage::Queued { replayed, .. }) = self.replay.take_if(ours) else {
            return None;
        };
        self.replay = Some(ReplayStage::WorkingOut);
        Some(ReplayWork::Settle { replayed, end })
    }

    /// 后台算好了：放下一项进队列，或者这条收尾、再开始排着的下一次请求。
    #[must_use]
    pub(crate) fn accept_replay_advance(
        &mut self,
        advance: ReplayAdvance,
        enqueue: &mut EnqueueOperation<'_>,
    ) -> Option<ReplayWork> {
        self.revision += 1;
        match advance {
            ReplayAdvance::Next {
                replayed,
                operation,
            } => {
                let task_id = enqueue(operation);
                self.replay = Some(ReplayStage::Queued { task_id, replayed });
                None
            }
            ReplayAdvance::Done {
                direction,
                finished,
            } => {
                self.replay = None;
                push_entry(self.stack_opposite(direction), finished);
                let next = self.requested.pop_front()?;
                self.start_replay(next)
            }
            // 之后排着的请求作废，它们是冲着这一串连着做的，停下以后再接着做会撤到用户没想到的地方。
            ReplayAdvance::Stopped {
                direction,
                finished,
                remaining,
            } => {
                self.replay = None;
                self.requested.clear();
                self.stack(direction).extend(remaining);
                push_entry(self.stack_opposite(direction), finished);
                None
            }
        }
    }

    fn start_replay(&mut self, direction: HistoryDirection) -> Option<ReplayWork> {
        let entry = self.stack(direction).pop()?;
        self.replay = Some(ReplayStage::WorkingOut);
        Some(ReplayWork::Start { entry, direction })
    }

    fn stack(&mut self, direction: HistoryDirection) -> &mut Vec<HistoryEntry> {
        match direction {
            HistoryDirection::Undo => &mut self.undo_stack,
            HistoryDirection::Redo => &mut self.redo_stack,
        }
    }

    /// 朝 `direction` 做完的，成为哪一边的一条。
    fn stack_opposite(&mut self, direction: HistoryDirection) -> &mut Vec<HistoryEntry> {
        match direction {
            HistoryDirection::Undo => &mut self.redo_stack,
            HistoryDirection::Redo => &mut self.undo_stack,
        }
    }
}

#[cfg(test)]
impl FileOperationHistory {
    /// 测试用：撤销栈顶那条时第一个要放进队列的操作，不动历史。
    pub(crate) fn next_undo_operation(&self) -> Option<QueuedFileOperation> {
        Some(self.undo_stack.last()?.items.last()?.undo_operation())
    }

    /// 测试用：重做栈顶那条时第一个要放进队列的操作，不动历史。
    pub(crate) fn next_redo_operation(&self) -> Option<QueuedFileOperation> {
        Some(self.redo_stack.last()?.items.first()?.redo_operation())
    }

    pub(crate) fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    fn depth(&self, direction: HistoryDirection) -> usize {
        match direction {
            HistoryDirection::Undo => self.undo_stack.len(),
            HistoryDirection::Redo => self.redo_stack.len(),
        }
    }
}

fn push_entry(stack: &mut Vec<HistoryEntry>, items: Vec<FileOperationHistoryItem>) {
    if !items.is_empty() {
        let stuck = false;
        stack.push(HistoryEntry { items, stuck });
    }
}

#[cfg(test)]
#[path = "operation_history_random_tests.rs"]
mod random_tests;
#[cfg(test)]
#[path = "operation_history_replay_tests.rs"]
mod replay_tests;
#[cfg(test)]
#[path = "operation_history_tests.rs"]
mod tests;
