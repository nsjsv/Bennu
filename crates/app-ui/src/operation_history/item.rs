//! 撤销记录里的一项：做了什么、怎么撤、怎么重做，做到一半停下时怎么拆开。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use file_core::{
    BatchRenameItem, CompletedBatchRename, TransferConflictStrategy, TrashRestoreEntry,
};
use file_operations::{
    CompletedTransfer, FileOperationHistoryEligibility, FileOperationOutcome, QueuedFileOperation,
    QueuedTransfer,
};

use super::HistoryDirection;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileOperationHistoryItem {
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    BatchRename {
        renames: Vec<CompletedBatchRename>,
    },
    CreateDirectory {
        path: PathBuf,
    },
    /// 高级新建文件夹成果。没移入条目时撤销 = 顶层新目录整批进回收站（与单建
    /// CreateDirectory 同语义）；移入过条目时撤销 = 条目挪回原位、删掉新建的空目录
    /// （与撤销收纳一致）。
    CreateDirectories {
        parent: PathBuf,
        leaves: Vec<String>,
        leaf_paths: Vec<PathBuf>,
        created: Vec<PathBuf>,
        moved: Vec<CompletedTransfer>,
    },
    CreateEmptyFile {
        path: PathBuf,
    },
    Trash {
        original_paths: Vec<PathBuf>,
        restore_entries: Vec<TrashRestoreEntry>,
    },
    /// 这次操作放出来的条目：从回收站还原的，或者转换、压缩、解压新生成的。撤销 = 移到回收站，
    /// 重做 = 从回收站拿回来。`trash_entries` 是撤销时它们在
    /// 回收站里的位置，还没撤销过时为空。
    Appeared {
        paths: Vec<PathBuf>,
        trash_entries: Vec<TrashRestoreEntry>,
    },
    Copy {
        transfers: Vec<CompletedTransfer>,
    },
    Move {
        transfers: Vec<CompletedTransfer>,
    },
    /// 停在一半的复制、移动多出来的东西（放了一半的文件夹；源都还在）。撤销、接着做剩下的之前先移到回收站，
    /// 收走就没有这一项了：没有「重做半个」这回事。
    LeftBehind {
        paths: Vec<PathBuf>,
    },
    GatheredIntoNewFolder {
        directory: PathBuf,
        moved: Vec<CompletedTransfer>,
    },
}

impl FileOperationHistoryItem {
    /// 任务记录面板里的一句话：做了什么、对谁（一项写名字，多项写个数）、到哪。
    pub(crate) fn summary(&self) -> String {
        match self {
            Self::Rename { from, to } => tr!("Rename %1 to %2", file_name(from), file_name(to)),
            Self::BatchRename { renames } => tr!("Batch Rename %1", items(renames.len())),
            Self::CreateDirectory { path } => tr!("New Folder %1", file_name(path)),
            Self::CreateDirectories { created, .. } => tr!("New Folders %1", items(created.len())),
            Self::CreateEmptyFile { path } => tr!("New File %1", file_name(path)),
            Self::Trash { original_paths, .. } => {
                tr!("Move to Trash %1", named_or_counted(original_paths))
            }
            Self::Appeared { paths, .. } => tr!("Created %1", named_or_counted(paths)),
            Self::Copy { transfers } => transfer_summary(tr!("Copy"), transfers),
            Self::Move { transfers } => transfer_summary(tr!("Move"), transfers),
            Self::LeftBehind { paths } => {
                tr!("Stopped before finishing %1", named_or_counted(paths))
            }
            Self::GatheredIntoNewFolder { directory, .. } => {
                tr!("New Folder with Selection %1", file_name(directory))
            }
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn items(count: usize) -> String {
    tr!("%1 items", count)
}

fn named_or_counted(paths: &[PathBuf]) -> String {
    match paths {
        [path] => file_name(path),
        paths => items(paths.len()),
    }
}

/// 「复制 3 项到 下载」：去处是第一项的目标所在的文件夹。
fn transfer_summary(verb: String, transfers: &[CompletedTransfer]) -> String {
    let what = match transfers {
        [transfer] => file_name(&transfer.source),
        transfers => items(transfers.len()),
    };
    match transfers
        .first()
        .and_then(|transfer| transfer.target.parent())
    {
        Some(destination) => tr!("%1 %2 to %3", verb, what, file_name(destination)),
        None => tr!("%1 %2", verb, what),
    }
}

/// 停下的复制、移动多出来的东西。
pub(super) fn take_left_behind(outcome: &mut FileOperationOutcome) -> Vec<PathBuf> {
    match outcome {
        FileOperationOutcome::Copy { left_behind, .. }
        | FileOperationOutcome::Move { left_behind, .. } => std::mem::take(left_behind),
        _ => Vec::new(),
    }
}

/// 一批里做成的那些：各自是从哪拿走、复制的。
fn sources_done(outcome: &FileOperationOutcome) -> HashSet<&Path> {
    match outcome {
        FileOperationOutcome::Copy { transfers, .. }
        | FileOperationOutcome::Move { transfers, .. } => {
            let sources = transfers.iter().map(|transfer| transfer.source.as_path());
            sources.collect()
        }
        FileOperationOutcome::Trash { entries, .. } => {
            let sources = entries.iter().map(|entry| entry.original_path.as_path());
            sources.collect()
        }
        FileOperationOutcome::Restore { entries, .. } => {
            let sources = entries.iter().map(|entry| entry.trash_path.as_path());
            sources.collect()
        }
        _ => HashSet::new(),
    }
}

/// 分成两份，空的那份是 `None`。
fn split_batch<T>(batch: Vec<T>, done: impl Fn(&T) -> bool) -> (Option<Vec<T>>, Option<Vec<T>>) {
    let (done, remaining): (Vec<_>, Vec<_>) = batch.into_iter().partition(done);
    let some = |batch: Vec<T>| (!batch.is_empty()).then_some(batch);
    (some(done), some(remaining))
}

impl FileOperationHistoryItem {
    fn appeared(paths: Vec<PathBuf>) -> Option<Self> {
        (!paths.is_empty()).then_some(Self::Appeared {
            paths,
            trash_entries: Vec::new(),
        })
    }

    pub(super) fn left_behind(paths: Vec<PathBuf>) -> Option<Self> {
        (!paths.is_empty()).then_some(Self::LeftBehind { paths })
    }

    /// 这个结果里能撤销的各项，按撤销时倒着来的先后。
    pub(super) fn from_outcome(mut outcome: FileOperationOutcome) -> Vec<Self> {
        let left_behind = Self::left_behind(take_left_behind(&mut outcome));
        let done = Self::done_by(outcome);
        done.into_iter().chain(left_behind).collect()
    }

    fn done_by(outcome: FileOperationOutcome) -> Option<Self> {
        match outcome {
            // 撤销收纳只在撤销时发生，它本身不再进历史。
            // 以管理员身份做的撤销不了：撤销按路径做。
            FileOperationOutcome::NoHistory
            | FileOperationOutcome::NewFolderUngathered { .. }
            | FileOperationOutcome::AdministratorCreated { .. }
            | FileOperationOutcome::AdministratorRenamed { .. } => None,
            FileOperationOutcome::Convert { outputs, .. } => Self::appeared(outputs),
            FileOperationOutcome::CreatedArchive { archive } => Self::appeared(vec![archive]),
            FileOperationOutcome::Extracted { placed } => Self::appeared(vec![placed]),
            FileOperationOutcome::Rename { from, to } => Some(Self::Rename { from, to }),
            FileOperationOutcome::BatchRename { renames } if !renames.is_empty() => {
                Some(Self::BatchRename { renames })
            }
            FileOperationOutcome::BatchRename { .. } => None,
            FileOperationOutcome::CreateDirectory { path } => Some(Self::CreateDirectory { path }),
            FileOperationOutcome::CreateDirectories {
                parent,
                leaves,
                leaf_paths,
                created,
                moved,
            } if !created.is_empty() => Some(Self::CreateDirectories {
                parent,
                leaves,
                leaf_paths,
                created,
                moved,
            }),
            FileOperationOutcome::CreateDirectories { .. } => None,
            FileOperationOutcome::CreateEmptyFile { path } => Some(Self::CreateEmptyFile { path }),
            FileOperationOutcome::Trash { entries, .. } if !entries.is_empty() => {
                Some(Self::Trash {
                    original_paths: entries
                        .iter()
                        .map(|entry| entry.original_path.clone())
                        .collect(),
                    restore_entries: entries,
                })
            }
            FileOperationOutcome::Trash { .. } => None,
            FileOperationOutcome::Restore { restored_paths, .. } => Self::appeared(restored_paths),
            FileOperationOutcome::Copy {
                transfers,
                history_eligibility: FileOperationHistoryEligibility::Replayable,
                ..
            } if !transfers.is_empty() => Some(Self::Copy { transfers }),
            FileOperationOutcome::Copy { .. } => None,
            FileOperationOutcome::Move {
                transfers,
                history_eligibility: FileOperationHistoryEligibility::Replayable,
                ..
            } if !transfers.is_empty() => Some(Self::Move { transfers }),
            FileOperationOutcome::Move { .. } => None,
            FileOperationOutcome::GatheredIntoNewFolder { directory, moved }
                if !moved.is_empty() =>
            {
                Some(Self::GatheredIntoNewFolder { directory, moved })
            }
            FileOperationOutcome::GatheredIntoNewFolder { .. } => None,
        }
    }

    pub(super) fn undo_operation(&self) -> QueuedFileOperation {
        match self {
            Self::Rename { from, to } => rename_operation(to.clone(), from),
            Self::BatchRename { renames } => QueuedFileOperation::BatchRename {
                items: reverse_batch_rename_items(renames),
            },
            Self::CreateDirectory { path } | Self::CreateEmptyFile { path } => {
                QueuedFileOperation::Trash {
                    paths: vec![path.clone()],
                }
            }
            // 移入过条目：与撤销收纳一致，条目挪回原位、新建的空目录逆序删除。
            Self::CreateDirectories {
                leaf_paths,
                created,
                moved,
                ..
            } if !moved.is_empty() => {
                let directory = leaf_paths.first().expect("移进了第一个叶子");
                QueuedFileOperation::UngatherNewFolder {
                    directory: directory.clone(),
                    restore_targets: transfer_sources(moved),
                    created_directories: created.clone(),
                }
            }
            // 没移入条目：与单建同语义，本次新建的顶层目录整批进回收站
            //（嵌套链只回收顶层，复用的已有目录不受影响）。
            Self::CreateDirectories { created, .. } => QueuedFileOperation::Trash {
                paths: top_level_directories(created),
            },
            Self::Trash {
                restore_entries, ..
            } => QueuedFileOperation::Restore {
                entries: restore_entries.clone(),
            },
            Self::Appeared { paths, .. } => QueuedFileOperation::Trash {
                paths: paths.clone(),
            },
            Self::Copy { transfers } => QueuedFileOperation::Trash {
                paths: transfer_targets(transfers),
            },
            Self::Move { transfers } => QueuedFileOperation::Move {
                transfers: reverse_transfers(transfers),
            },
            Self::LeftBehind { paths } => QueuedFileOperation::Trash {
                paths: paths.clone(),
            },
            Self::GatheredIntoNewFolder { directory, moved } => {
                QueuedFileOperation::UngatherNewFolder {
                    directory: directory.clone(),
                    restore_targets: transfer_sources(moved),
                    created_directories: vec![directory.clone()],
                }
            }
        }
    }

    pub(super) fn redo_operation(&self) -> QueuedFileOperation {
        match self {
            Self::Rename { from, to } => rename_operation(from.clone(), to),
            Self::BatchRename { renames } => QueuedFileOperation::BatchRename {
                items: forward_batch_rename_items(renames),
            },
            Self::CreateDirectory { path } => QueuedFileOperation::CreateDirectory {
                parent: parent_of(path),
            },
            Self::CreateEmptyFile { path } => create_empty_file_operation(path),
            // 按原叶子链重建；移入过的条目撤销时回了原位，照样再移进去。
            Self::CreateDirectories {
                parent,
                leaves,
                moved,
                ..
            } => QueuedFileOperation::CreateDirectories {
                parent: parent.clone(),
                names: leaves.clone(),
                gather_sources: transfer_sources(moved),
            },
            Self::Trash { original_paths, .. } => QueuedFileOperation::Trash {
                paths: original_paths.clone(),
            },
            Self::Appeared { trash_entries, .. } => QueuedFileOperation::Restore {
                entries: trash_entries.clone(),
            },
            Self::Copy { transfers } => QueuedFileOperation::Copy {
                transfers: forward_transfers(transfers),
            },
            Self::Move { transfers } => QueuedFileOperation::Move {
                transfers: forward_transfers(transfers),
            },
            Self::LeftBehind { paths } => QueuedFileOperation::Trash {
                paths: paths.clone(),
            },
            // 重做沿用原目录名;若名字在撤销期间被占,执行器会按同一规则重选。
            Self::GatheredIntoNewFolder { directory, moved } => {
                QueuedFileOperation::GatherSelectionIntoNewFolder {
                    directory: directory.clone(),
                    sources: transfer_sources(moved),
                }
            }
        }
    }

    /// 这一项朝 `direction` 做成了 `outcome`：反方向的那一摞里该是什么。
    pub(super) fn after(
        self,
        direction: HistoryDirection,
        outcome: FileOperationOutcome,
    ) -> Vec<Self> {
        match (direction, self, outcome) {
            (_, Self::LeftBehind { .. }, _) => Vec::new(),
            (HistoryDirection::Redo, _, outcome) => Self::from_outcome(outcome),
            (
                HistoryDirection::Undo,
                Self::Trash { .. },
                FileOperationOutcome::Restore { restored_paths, .. },
            ) => vec![Self::Trash {
                original_paths: restored_paths,
                restore_entries: Vec::new(),
            }],
            (
                HistoryDirection::Undo,
                Self::Appeared { paths, .. },
                FileOperationOutcome::Trash { entries, .. },
            ) if !entries.is_empty() => vec![Self::Appeared {
                paths,
                trash_entries: entries,
            }],
            // 那块盘上没有回收站，要不要永久删掉问用户：拿不回来，没有重做。
            (HistoryDirection::Undo, Self::Appeared { .. }, _) => Vec::new(),
            (HistoryDirection::Undo, item, _) => vec![item],
        }
    }

    /// 朝 `direction` 做到一半停下了：(做成的部分, 没做的部分)。整批一起成、一起不成的都算没做。
    pub(super) fn split(
        self,
        direction: HistoryDirection,
        stopped: &FileOperationOutcome,
    ) -> (Option<Self>, Option<Self>) {
        let done = sources_done(stopped);
        let moved = |transfer: &CompletedTransfer| match direction {
            HistoryDirection::Undo => done.contains(transfer.target.as_path()),
            HistoryDirection::Redo => done.contains(transfer.source.as_path()),
        };
        let taken = |path: &PathBuf| done.contains(path.as_path());
        let restored = |entry: &TrashRestoreEntry| done.contains(entry.trash_path.as_path());
        let original_paths = |entries: &[TrashRestoreEntry]| {
            let paths = entries.iter().map(|entry| entry.original_path.clone());
            paths.collect::<Vec<_>>()
        };
        match (self, direction) {
            (Self::Copy { transfers }, _) => {
                let (done, remaining) = split_batch(transfers, moved);
                let item = |transfers| Self::Copy { transfers };
                (done.map(item), remaining.map(item))
            }
            (Self::Move { transfers }, _) => {
                let (done, remaining) = split_batch(transfers, moved);
                let item = |transfers| Self::Move { transfers };
                (done.map(item), remaining.map(item))
            }
            (Self::LeftBehind { paths }, _) => {
                let (done, remaining) = split_batch(paths, taken);
                let item = |paths| Self::LeftBehind { paths };
                (done.map(item), remaining.map(item))
            }
            (
                Self::Trash {
                    restore_entries, ..
                },
                HistoryDirection::Undo,
            ) => {
                let (done, remaining) = split_batch(restore_entries, restored);
                let item = |restore_entries: Vec<_>| Self::Trash {
                    original_paths: original_paths(&restore_entries),
                    restore_entries,
                };
                (done.map(item), remaining.map(item))
            }
            (Self::Trash { original_paths, .. }, HistoryDirection::Redo) => {
                let (done, remaining) = split_batch(original_paths, taken);
                let item = |original_paths| Self::Trash {
                    original_paths,
                    restore_entries: Vec::new(),
                };
                (done.map(item), remaining.map(item))
            }
            (Self::Appeared { paths, .. }, HistoryDirection::Undo) => {
                let (done, remaining) = split_batch(paths, taken);
                let item = |paths| Self::Appeared {
                    paths,
                    trash_entries: Vec::new(),
                };
                (done.map(item), remaining.map(item))
            }
            (Self::Appeared { trash_entries, .. }, HistoryDirection::Redo) => {
                let (done, remaining) = split_batch(trash_entries, restored);
                let item = |trash_entries: Vec<_>| Self::Appeared {
                    paths: original_paths(&trash_entries),
                    trash_entries,
                };
                (done.map(item), remaining.map(item))
            }
            (
                whole @ (Self::Rename { .. }
                | Self::BatchRename { .. }
                | Self::CreateDirectory { .. }
                | Self::CreateDirectories { .. }
                | Self::CreateEmptyFile { .. }
                | Self::GatheredIntoNewFolder { .. }),
                _,
            ) => (None, Some(whole)),
        }
    }
}

fn rename_operation(path: PathBuf, target: &Path) -> QueuedFileOperation {
    let name = target.file_name().expect("改成的都有名字");
    QueuedFileOperation::Rename {
        path,
        new_name: name.to_os_string(),
    }
}

/// 新建的东西所在的文件夹。
fn parent_of(created: &Path) -> PathBuf {
    let parent = created.parent().expect("新建的都在一个文件夹里");
    parent.to_path_buf()
}

/// 重做时按原来的名字再建（被占用时照常编号）。
fn create_empty_file_operation(path: &Path) -> QueuedFileOperation {
    QueuedFileOperation::CreateEmptyFile {
        parent: parent_of(path),
        name: file_name(path),
    }
}

fn forward_transfers(transfers: &[CompletedTransfer]) -> Vec<QueuedTransfer> {
    transfers
        .iter()
        .map(|transfer| QueuedTransfer {
            source: transfer.source.clone(),
            target: transfer.target.clone(),
            conflict_strategy: TransferConflictStrategy::Fail,
        })
        .collect()
}

fn reverse_transfers(transfers: &[CompletedTransfer]) -> Vec<QueuedTransfer> {
    transfers
        .iter()
        .rev()
        .map(|transfer| QueuedTransfer {
            source: transfer.target.clone(),
            target: transfer.source.clone(),
            conflict_strategy: TransferConflictStrategy::Fail,
        })
        .collect()
}

fn forward_batch_rename_items(renames: &[CompletedBatchRename]) -> Vec<BatchRenameItem> {
    renames
        .iter()
        .map(|rename| BatchRenameItem {
            from: rename.from.clone(),
            to: rename.to.clone(),
        })
        .collect()
}

fn reverse_batch_rename_items(renames: &[CompletedBatchRename]) -> Vec<BatchRenameItem> {
    renames
        .iter()
        .rev()
        .map(|rename| BatchRenameItem {
            from: rename.to.clone(),
            to: rename.from.clone(),
        })
        .collect()
}

fn transfer_targets(transfers: &[CompletedTransfer]) -> Vec<PathBuf> {
    transfers
        .iter()
        .rev()
        .map(|transfer| transfer.target.clone())
        .collect()
}

fn transfer_sources(transfers: &[CompletedTransfer]) -> Vec<PathBuf> {
    transfers
        .iter()
        .map(|transfer| transfer.source.clone())
        .collect()
}

/// 新建目录里去掉是另一个新建目录后代的项：顶层目录整棵进回收站，不留下空壳中间层。
fn top_level_directories(created: &[PathBuf]) -> Vec<PathBuf> {
    created
        .iter()
        .filter(|path| {
            !created
                .iter()
                .any(|other| *other != **path && path.strip_prefix(other).is_ok())
        })
        .cloned()
        .collect()
}
