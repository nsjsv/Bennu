//! 撤销 / 重做历史。一条记录可以有多项：一次普通操作是一项，一个动作是它做过的各项。
//! 重放一条记录时一次只往队列里放一项，这一项结束了再放下一项；中途停下时，做完的和没做的
//! 各成一条，再按一次接着做剩下的。

use std::collections::VecDeque;

use file_operations::{FileOperationOutcome, QueuedFileOperation};

use crate::model::release_in_background;

mod item;
use item::take_left_behind;
pub(crate) use item::FileOperationHistoryItem;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryDirection {
    Undo,
    Redo,
}

/// 一个队列任务怎么结束的，带着它已经生效的部分。
#[derive(Debug)]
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
struct HistoryEntry {
    items: Vec<FileOperationHistoryItem>,
    /// 上次重放失败，一点都没做动（盘拔了，或者东西永久没了）。
    stuck: bool,
}

#[derive(Debug, Default)]
pub(crate) struct FileOperationHistory {
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    replay: Option<HistoryReplay>,
    /// 重放进行中又按的撤销 / 重做，前一条结束后按顺序开始。
    requested: VecDeque<HistoryDirection>,
}

/// 正在重放的一条记录。
#[derive(Debug)]
struct HistoryReplay {
    direction: HistoryDirection,
    /// 还没放进队列的项，下一项在末尾：撤销从最后一步倒着来，重做从第一步来。
    remaining: Vec<FileOperationHistoryItem>,
    /// 做完的项变成的反方向的项，按做完的顺序。
    finished: Vec<FileOperationHistoryItem>,
    /// 放进队列、正在等结果的那一项和它的任务。
    running: Option<(u64, FileOperationHistoryItem)>,
    /// 这一条上次就一点都没做动（[`HistoryEntry::stuck`]）。
    was_stuck: bool,
}

impl FileOperationHistory {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 普通操作（不是重放）结束：做成的部分记成一条。做完的操作即使没有可撤销的东西，
    /// 也让重做作废，因为文件已经变了；什么都没做成的停下不动历史。
    pub(crate) fn record(&mut self, end: TaskEnd) {
        match end {
            TaskEnd::Completed(outcome) => {
                push_entry(
                    &mut self.undo_stack,
                    FileOperationHistoryItem::from_outcome(outcome),
                );
                self.drop_redo();
            }
            TaskEnd::Failed {
                partial: partial_outcome,
                ..
            }
            | TaskEnd::Canceled(partial_outcome) => {
                let items = FileOperationHistoryItem::from_outcome(partial_outcome);
                if !items.is_empty() {
                    push_entry(&mut self.undo_stack, items);
                    self.drop_redo();
                }
            }
        }
    }

    fn drop_redo(&mut self) {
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
        self.running_task_id() == Some(task_id)
    }

    /// Ctrl+Z / Ctrl+Shift+Z。有重放在跑时排队，等它结束再做。
    pub(crate) fn request(
        &mut self,
        direction: HistoryDirection,
        enqueue: &mut EnqueueOperation<'_>,
    ) {
        if self.replay.is_some() {
            self.requested.push_back(direction);
            return;
        }
        self.start_replay(direction, enqueue);
    }

    /// 重放的那一项结束了：做完就放下一项，停下就把这条拆开放回去。
    pub(crate) fn accept_replay_end(
        &mut self,
        task_id: u64,
        end: TaskEnd,
        enqueue: &mut EnqueueOperation<'_>,
    ) {
        let Some(replay) = self.replay.as_mut() else {
            return;
        };
        let Some((_, item)) = replay
            .running
            .take_if(|(running_task_id, _)| *running_task_id == task_id)
        else {
            return;
        };
        match end {
            TaskEnd::Completed(outcome) => {
                replay
                    .finished
                    .extend(item.after(replay.direction, outcome));
                self.advance_replay(enqueue)
            }
            TaskEnd::Failed { .. } | TaskEnd::Canceled(_) => {
                let failed = matches!(end, TaskEnd::Failed { .. });
                let mut outcome = end.outcome();
                let left_behind = take_left_behind(&mut outcome);
                let (finished, remaining) = item.split(replay.direction, &outcome);
                let finished = finished.map(|item| item.after(replay.direction, outcome));
                replay.finished.extend(finished.into_iter().flatten());
                replay.remaining.extend(remaining);
                // 下一次从末尾做起：多出来的先收走，剩下的才放得回去。
                replay
                    .remaining
                    .extend(FileOperationHistoryItem::left_behind(left_behind));
                let stuck = failed && replay.finished.is_empty();
                if stuck && replay.was_stuck {
                    // 再试多少次都一样，留着就把更早的全挡住了。错在哪已经报给用户。
                    replay.remaining.clear();
                }
                self.stop_replay(stuck);
            }
        }
    }

    fn running_task_id(&self) -> Option<u64> {
        self.replay
            .as_ref()
            .and_then(|replay| replay.running.as_ref())
            .map(|(task_id, _)| *task_id)
    }

    fn start_replay(&mut self, direction: HistoryDirection, enqueue: &mut EnqueueOperation<'_>) {
        let stack = match direction {
            HistoryDirection::Undo => &mut self.undo_stack,
            HistoryDirection::Redo => &mut self.redo_stack,
        };
        let Some(HistoryEntry { mut items, stuck }) = stack.pop() else {
            return;
        };
        if direction == HistoryDirection::Redo {
            items.reverse();
        }
        self.replay = Some(HistoryReplay {
            direction,
            remaining: items,
            finished: Vec::new(),
            running: None,
            was_stuck: stuck,
        });
        self.advance_replay(enqueue)
    }

    /// 放下一项进队列。这条做完了就收尾，再开始排着的下一次请求。
    fn advance_replay(&mut self, enqueue: &mut EnqueueOperation<'_>) {
        let Some(replay) = self.replay.as_mut() else {
            return;
        };
        let Some(item) = replay.remaining.pop() else {
            self.finish_replay();
            if let Some(direction) = self.requested.pop_front() {
                self.start_replay(direction, enqueue);
            }
            return;
        };
        let operation = match replay.direction {
            HistoryDirection::Undo => item.undo_operation(),
            HistoryDirection::Redo => item.redo_operation(),
        };
        replay.running = Some((enqueue(operation), item));
    }

    /// 整条都做完：做完的项成为另一边的一条。
    fn finish_replay(&mut self) {
        if let Some(replay) = self.replay.take() {
            self.push_finished(replay.direction, replay.finished);
        }
    }

    /// 停下：做完的成为另一边的一条，没做的按原来的顺序放回原来的栈。之后排着的请求作废，
    /// 它们是冲着这一串连着做的，停下以后再接着做会撤到用户没想到的地方。
    fn stop_replay(&mut self, stuck: bool) {
        self.requested.clear();
        let Some(replay) = self.replay.take() else {
            return;
        };
        let mut items = replay.remaining;
        let stack = match replay.direction {
            HistoryDirection::Undo => &mut self.undo_stack,
            HistoryDirection::Redo => {
                items.reverse();
                &mut self.redo_stack
            }
        };
        if !items.is_empty() {
            stack.push(HistoryEntry { items, stuck });
        }
        self.push_finished(replay.direction, replay.finished);
    }

    fn push_finished(
        &mut self,
        direction: HistoryDirection,
        mut finished: Vec<FileOperationHistoryItem>,
    ) {
        match direction {
            HistoryDirection::Undo => {
                finished.reverse();
                push_entry(&mut self.redo_stack, finished);
            }
            HistoryDirection::Redo => push_entry(&mut self.undo_stack, finished),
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
