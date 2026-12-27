//! 重放一条记录：一次一项，这一项结束了再算下一项。算下一项、收上一项的结果都要把这一批逐个过一遍，几万个要好
//! 一阵，所以做成拿得走的一份活（[`ReplayWork`]），在后台做完再交回来（[`ReplayAdvance`]）。

use file_operations::QueuedFileOperation;

use super::item::take_left_behind;
use super::{FileOperationHistoryItem, HistoryDirection, HistoryEntry, TaskEnd};
use crate::tag_names::TagNamesChange;

/// 正在重放的一条记录。
#[derive(Debug, Clone)]
pub(crate) struct HistoryReplay {
    direction: HistoryDirection,
    /// 还没放进队列的项，下一项在末尾：撤销从最后一步倒着来，重做从第一步来。
    remaining: Vec<FileOperationHistoryItem>,
    /// 做完的项变成的反方向的项，按做完的顺序。
    finished: Vec<FileOperationHistoryItem>,
    /// 这一条上次就一点都没做动（[`HistoryEntry::stuck`]）。
    was_stuck: bool,
}

/// 放进了队列、正在等结果的那一项。
#[derive(Debug, Clone)]
pub(crate) struct ReplayedItem {
    item: FileOperationHistoryItem,
    replay: HistoryReplay,
}

#[derive(Debug, Clone)]
pub(crate) enum ReplayWork {
    Start {
        entry: HistoryEntry,
        direction: HistoryDirection,
    },
    Settle {
        replayed: Box<ReplayedItem>,
        end: TaskEnd,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum ReplayAdvance {
    /// 下一项，要放进队列。
    Next {
        replayed: Box<ReplayedItem>,
        operation: QueuedFileOperation,
    },
    /// 整条做完了，做完的项成为另一边的一条。
    Done {
        direction: HistoryDirection,
        finished: Vec<FileOperationHistoryItem>,
    },
    /// 停下了：没做的按原来的顺序放回原来那边。
    Stopped {
        direction: HistoryDirection,
        finished: Vec<FileOperationHistoryItem>,
        remaining: Option<HistoryEntry>,
    },
}

impl ReplayAdvance {
    /// 下一项是整支改标签的：设置里跟着换的那几样，朝哪个方向再做一遍。
    pub(crate) fn tag_names(&self) -> Option<(&TagNamesChange, HistoryDirection)> {
        match self {
            Self::Next { replayed, .. } => match &replayed.item {
                FileOperationHistoryItem::ChangeTags {
                    names: Some(names), ..
                } => Some((names, replayed.replay.direction)),
                _ => None,
            },
            Self::Done { .. } | Self::Stopped { .. } => None,
        }
    }
}

impl ReplayWork {
    pub(crate) fn carry_out(self) -> ReplayAdvance {
        match self {
            Self::Start { entry, direction } => {
                let HistoryEntry { mut items, stuck } = entry;
                if direction == HistoryDirection::Redo {
                    items.reverse();
                }
                let replay = HistoryReplay {
                    direction,
                    remaining: items,
                    finished: Vec::new(),
                    was_stuck: stuck,
                };
                replay.advance()
            }
            Self::Settle { replayed, end } => replayed.settle(end),
        }
    }
}

impl HistoryReplay {
    fn advance(mut self) -> ReplayAdvance {
        let Some(item) = self.remaining.pop() else {
            let direction = self.direction;
            let (finished, _) = self.in_execution_order();
            return ReplayAdvance::Done {
                direction,
                finished,
            };
        };
        let operation = match self.direction {
            HistoryDirection::Undo => item.undo_operation(),
            HistoryDirection::Redo => item.redo_operation(),
        };
        let replayed = Box::new(ReplayedItem { item, replay: self });
        ReplayAdvance::Next {
            replayed,
            operation,
        }
    }

    /// 做完的、没做的，都按执行的先后排。
    fn in_execution_order(self) -> (Vec<FileOperationHistoryItem>, Vec<FileOperationHistoryItem>) {
        let (mut finished, mut remaining) = (self.finished, self.remaining);
        match self.direction {
            HistoryDirection::Undo => finished.reverse(),
            HistoryDirection::Redo => remaining.reverse(),
        }
        (finished, remaining)
    }
}

impl ReplayedItem {
    /// 做完就算下一项，停下就把这条拆开。
    fn settle(self, end: TaskEnd) -> ReplayAdvance {
        let Self { item, mut replay } = self;
        let direction = replay.direction;
        let failed = match end {
            TaskEnd::Completed(outcome) => {
                replay.finished.extend(item.after(direction, outcome));
                return replay.advance();
            }
            TaskEnd::Failed { .. } => true,
            TaskEnd::Canceled(_) => false,
        };
        let mut outcome = end.outcome();
        let left_behind = take_left_behind(&mut outcome);
        let (done, remaining) = item.split(direction, &outcome);
        let done = done.map(|item| item.after(direction, outcome));
        replay.finished.extend(done.into_iter().flatten());
        replay.remaining.extend(remaining);
        // 下一次从末尾做起：多出来的先收走，剩下的才放得回去。
        let left_behind = FileOperationHistoryItem::left_behind(left_behind);
        replay.remaining.extend(left_behind);
        let stuck = failed && replay.finished.is_empty();
        // 再试多少次都一样，留着就把更早的全挡住了。错在哪已经报给用户。
        let given_up = stuck && replay.was_stuck;
        let (finished, items) = replay.in_execution_order();
        ReplayAdvance::Stopped {
            direction,
            finished,
            remaining: (!given_up).then_some(HistoryEntry { items, stuck }),
        }
    }
}
