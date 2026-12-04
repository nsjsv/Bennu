//! 传入条目占位的派生层:占位不是独立状态,而是从操作队列按目标目录建的传入条目
//! (`FileOperationQueue::incoming`)推导的纯函数结果。任务终结后占位自动消失,无清理逻辑、无漂移可能。
//!
//! 排序语义对齐 `file_core::sort`(sort.rs 的 compare_entries):
//! 先 directories_first,再按字段比较,平局回退名字,最后套方向。

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use file_core::byte_progress::active_byte_fraction;
use file_core::{compare_names, DirectoryEntry, SortDirection, SortField};

use file_operations::{FileOperationQueue, IncomingDirectory, TransferEntrySnapshotState};

mod merged_items;
pub(crate) use merged_items::{
    merge_entries_with_placeholders, MergedChunk, MergedTransferItem, MergedTransferItems,
    PlaceholderPlacement,
};

/// 目标目录正在传入的顶层条目占位。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TransferPlaceholder {
    /// 最终落地名(含重名序号),占位行直接显示。
    pub(crate) name: String,
    /// 落地后的完整路径：按它在目录条目里找同名的真实条目。
    pub(crate) target: PathBuf,
    pub(crate) is_directory: bool,
    /// `Some(0..1)` 走进度环;`None` 表示未开始/字节数未知,画空环。
    pub(crate) progress: Option<f32>,
    /// 子树整体字节量(复制文件夹时为清单合计),Size 排序键;未知按 0。
    pub(crate) total_bytes: Option<u64>,
    /// 任务入队时刻,Modified 排序键(≈最新落地)。
    pub(crate) enqueued_at: SystemTime,
}

/// 占位插入位置使用的排序配置,来自视图当前目录的实际排序
/// (根目录为扫描选项,展开目录为各自的 directory_order_phase)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TransferSortOptions {
    pub(crate) field: SortField,
    pub(crate) direction: SortDirection,
    pub(crate) directories_first: bool,
}

/// 一个目录正在传入的条目（复制入队后很快就有，移动的项在真的复制字节时才有）。
///
/// 排好的行流、格子只拿修订号当指纹，占位等真要重排时才派生：一万个文件传进来时，每帧派生一遍
/// 再整份哈希，光这一项就占了界面线程一成（2026-11-28 实测）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct IncomingPlaceholders<'a>(Option<&'a IncomingDirectory>);

impl<'a> IncomingPlaceholders<'a> {
    pub(crate) fn of(queue: &'a FileOperationQueue, directory: &Path) -> Self {
        Self(queue.incoming(directory))
    }

    /// 内容变了就换；没有传入的条目时为 `None`。
    pub(crate) fn revision(self) -> Option<u64> {
        self.0.map(IncomingDirectory::revision)
    }

    pub(crate) fn is_empty(self) -> bool {
        self.0.is_none()
    }

    pub(crate) fn len(self) -> usize {
        self.0.map_or(0, |incoming| incoming.entries().len())
    }

    pub(crate) fn placeholders(self) -> Vec<TransferPlaceholder> {
        let Some(incoming) = self.0 else {
            return Vec::new();
        };
        incoming
            .entries()
            .map(|entry| {
                let snapshot = &entry.snapshot;
                let progress = match snapshot.state {
                    TransferEntrySnapshotState::Completed => Some(1.0),
                    TransferEntrySnapshotState::Queued => None,
                    TransferEntrySnapshotState::Active => snapshot
                        .completed_bytes
                        .zip(snapshot.total_bytes)
                        .and_then(|(completed, total)| active_byte_fraction(completed, total)),
                };
                TransferPlaceholder {
                    name: snapshot
                        .target
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    target: snapshot.target.clone(),
                    is_directory: snapshot.is_directory,
                    progress,
                    total_bytes: snapshot.total_bytes,
                    enqueued_at: entry.enqueued_at,
                }
            })
            .collect()
    }
}

/// 目标为 `directory` 的传输占位。
#[cfg(test)]
pub(crate) fn transfer_placeholders_for_directory(
    queue: &FileOperationQueue,
    directory: &Path,
) -> Vec<TransferPlaceholder> {
    IncomingPlaceholders::of(queue, directory).placeholders()
}

/// 占位相对真实条目的排序位置:Greater 表示占位应排在条目之后。
/// 与 sort.rs 一致:directories_first 先行且不受方向反转。
pub(crate) fn compare_placeholder_with_entry(
    placeholder: &TransferPlaceholder,
    entry: &DirectoryEntry,
    sort: TransferSortOptions,
) -> Ordering {
    if sort.directories_first
        && placeholder.is_directory != (entry.kind() == file_core::FileKind::Directory)
    {
        return if placeholder.is_directory {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }

    let field_ordering = match sort.field {
        SortField::Name => compare_names(OsStr::new(&placeholder.name), entry.name()),
        SortField::Size => placeholder
            .total_bytes
            .unwrap_or(0)
            .cmp(&entry.metadata().len)
            .then_with(|| compare_names(OsStr::new(&placeholder.name), entry.name())),
        SortField::Kind => placeholder_kind_rank(placeholder.is_directory)
            .cmp(&entry_kind_rank(entry))
            .then_with(|| compare_names(OsStr::new(&placeholder.name), entry.name())),
        SortField::Modified => Some(placeholder.enqueued_at)
            .cmp(&entry.metadata().modified)
            .then_with(|| compare_names(OsStr::new(&placeholder.name), entry.name())),
        // 正在传进来的东西，修改和状态改变都发生在排队之后，都按排队时间算。
        SortField::Changed => Some(placeholder.enqueued_at)
            .cmp(&entry.changed())
            .then_with(|| compare_names(OsStr::new(&placeholder.name), entry.name())),
    };
    apply_sort_direction(field_ordering, sort.direction)
}

fn compare_placeholder_with_placeholder(
    left: &TransferPlaceholder,
    right: &TransferPlaceholder,
    sort: TransferSortOptions,
) -> Ordering {
    if sort.directories_first && left.is_directory != right.is_directory {
        return if left.is_directory {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    let field_ordering = match sort.field {
        SortField::Name => compare_names(OsStr::new(&left.name), OsStr::new(&right.name)),
        SortField::Size => left
            .total_bytes
            .unwrap_or(0)
            .cmp(&right.total_bytes.unwrap_or(0))
            .then_with(|| compare_names(OsStr::new(&left.name), OsStr::new(&right.name))),
        SortField::Kind => placeholder_kind_rank(left.is_directory)
            .cmp(&placeholder_kind_rank(right.is_directory))
            .then_with(|| compare_names(OsStr::new(&left.name), OsStr::new(&right.name))),
        SortField::Modified | SortField::Changed => left
            .enqueued_at
            .cmp(&right.enqueued_at)
            .then_with(|| compare_names(OsStr::new(&left.name), OsStr::new(&right.name))),
    };
    apply_sort_direction(field_ordering, sort.direction)
}

/// 占位在 Kind 排序下的档位:只区分目录/文件,与 sort.rs 的 kind_rank
/// 对齐(目录 0、文件 1);符号链接落地后按扩展名图标呈现,归入文件档。
fn placeholder_kind_rank(is_directory: bool) -> u8 {
    if is_directory {
        0
    } else {
        1
    }
}

fn entry_kind_rank(entry: &DirectoryEntry) -> u8 {
    match entry.kind() {
        file_core::FileKind::Directory => 0,
        file_core::FileKind::File => 1,
        file_core::FileKind::Symlink => 2,
        file_core::FileKind::Other => 3,
    }
}

fn apply_sort_direction(ordering: Ordering, direction: SortDirection) -> Ordering {
    match direction {
        SortDirection::Ascending => ordering,
        SortDirection::Descending => ordering.reverse(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use file_core::{DirectoryEntry, EntryMetadata, FileKind, SortDirection, SortField};

    use super::*;
    use crate::model::DirectoryEntrySnapshot;

    fn entry(path: &str, kind: FileKind, len: u64, modified: Option<SystemTime>) -> DirectoryEntry {
        DirectoryEntry::new(
            PathBuf::from(path),
            kind,
            EntryMetadata {
                len,
                modified,
                ..EntryMetadata::default()
            },
            false,
            false,
            false,
        )
    }

    fn placeholder(name: &str, is_directory: bool, progress: Option<f32>) -> TransferPlaceholder {
        TransferPlaceholder {
            name: name.to_owned(),
            target: Path::new("/target").join(name),
            is_directory,
            progress,
            total_bytes: Some(500),
            enqueued_at: SystemTime::UNIX_EPOCH,
        }
    }

    fn name_sort(direction: SortDirection) -> TransferSortOptions {
        TransferSortOptions {
            field: SortField::Name,
            direction,
            directories_first: false,
        }
    }

    #[test]
    fn terminal_tasks_stop_producing_placeholders() {
        let directory = Path::new("/target");
        let mut queue = FileOperationQueue::new();
        let running_id = enqueue_transfer(&mut queue, vec![transfer("/target/incoming.txt")]);
        let canceled_id = enqueue_transfer(&mut queue, vec![transfer("/target/canceled.txt")]);
        queue.cancel(canceled_id);
        queue.finish(canceled_id, file_operations::FileOperationFinish::Canceled);
        queue.finish(
            running_id,
            file_operations::FileOperationFinish::Failed(
                "disk full".to_owned(),
                file_operations::FileOperationOutcome::NoHistory,
            ),
        );

        assert!(transfer_placeholders_for_directory(&queue, directory).is_empty());
    }

    #[test]
    fn queued_copy_shows_placeholders_with_unknown_progress() {
        let directory = Path::new("/target");
        let mut queue = FileOperationQueue::new();
        enqueue_transfer(
            &mut queue,
            vec![transfer("/target/b.txt"), transfer("/target/a.txt")],
        );

        let placeholders = transfer_placeholders_for_directory(&queue, directory);
        assert_eq!(placeholders.len(), 2);
        assert!(placeholders
            .iter()
            .all(|placeholder| placeholder.progress.is_none()));
        assert_eq!(placeholders[0].name, "b.txt");
    }

    #[test]
    fn move_task_without_transfer_progress_stays_empty() {
        let directory = Path::new("/target");
        let mut queue = FileOperationQueue::new();
        enqueue_move(&mut queue, vec![transfer("/target/renamed.txt")]);

        // 执行器不报的项（同盘改名）就没有占位。
        assert!(transfer_placeholders_for_directory(&queue, directory).is_empty());
    }

    #[test]
    fn running_snapshot_progress_maps_to_ring_fraction_and_completion() {
        use file_operations::{
            TransferEntryChange, TransferEntrySnapshot, TransferEntrySnapshotState,
        };

        let directory = Path::new("/target");
        let mut queue = FileOperationQueue::new();
        let task_id = enqueue_transfer(&mut queue, vec![transfer("/target/incoming.txt")]);
        queue.update_incoming(
            task_id,
            vec![TransferEntryChange {
                index: 0,
                snapshot: TransferEntrySnapshot {
                    target: PathBuf::from("/target/incoming.txt"),
                    is_directory: false,
                    completed_bytes: Some(250),
                    total_bytes: Some(1_000),
                    state: TransferEntrySnapshotState::Active,
                },
            }],
        );

        let placeholders = transfer_placeholders_for_directory(&queue, directory);
        assert_eq!(placeholders.len(), 1);
        let progress = placeholders[0]
            .progress
            .expect("active transfer has a fraction");
        assert!((progress - 0.25).abs() < 0.001, "got {progress}");

        // 完成态精确 1.0;排队态保持 None(空环)。
        queue.update_incoming(
            task_id,
            vec![TransferEntryChange {
                index: 0,
                snapshot: TransferEntrySnapshot {
                    target: PathBuf::from("/target/incoming.txt"),
                    is_directory: false,
                    completed_bytes: Some(1_000),
                    total_bytes: Some(1_000),
                    state: TransferEntrySnapshotState::Completed,
                },
            }],
        );
        let placeholders = transfer_placeholders_for_directory(&queue, directory);
        assert_eq!(placeholders[0].progress, Some(1.0));
    }

    #[test]
    fn placeholders_match_only_their_target_directory() {
        let mut queue = FileOperationQueue::new();
        enqueue_transfer(&mut queue, vec![transfer("/elsewhere/file.txt")]);

        assert!(transfer_placeholders_for_directory(&queue, Path::new("/target")).is_empty());
        assert_eq!(
            transfer_placeholders_for_directory(&queue, Path::new("/elsewhere")).len(),
            1
        );
    }

    #[test]
    fn same_name_placeholder_decorates_the_entry_without_a_duplicate_row() {
        // 目录复制期间目标目录从创建起就与占位同名并存:同名占位必须挂到
        // 真实行上做装饰,而不是再渲染一行独立占位(两行同名)。
        let entries: DirectoryEntrySnapshot =
            vec![entry("/target/incoming.bin", FileKind::File, 100, None)].into();
        let placeholders = [placeholder("incoming.bin", false, Some(0.25))];

        let merged = merge_entries_with_placeholders(
            &entries,
            &placeholders,
            name_sort(SortDirection::Ascending),
        )
        .iter()
        .collect::<Vec<_>>();

        assert_eq!(merged.len(), 1);
        match &merged[0] {
            MergedTransferItem::Entry { transfer, .. } => {
                let transfer = transfer
                    .as_ref()
                    .expect("same-name transfer decorates the entry");
                assert_eq!(transfer.name, "incoming.bin");
                assert_eq!(transfer.progress, Some(0.25));
            }
            MergedTransferItem::Placeholder(_) => {
                panic!("placeholder must not duplicate the entry")
            }
        }
    }

    /// 同名查找只替占位做：每个占位挂到自己那一行（同名的以最后一个为准），别的行不带进度，
    /// 没有同名行的占位按排序单独成行。
    #[test]
    fn placeholders_decorate_exactly_their_own_rows() {
        let entries: DirectoryEntrySnapshot = vec![
            entry("/target/a.bin", FileKind::File, 1, None),
            entry("/target/b.bin", FileKind::File, 1, None),
            entry("/target/c.bin", FileKind::File, 1, None),
            entry("/target/e.bin", FileKind::File, 1, None),
        ]
        .into();
        let placeholders = [
            placeholder("b.bin", false, Some(0.1)),
            placeholder("e.bin", false, Some(0.2)),
            placeholder("d.bin", false, Some(0.3)),
            placeholder("b.bin", false, Some(0.4)),
        ];

        let merged = merge_entries_with_placeholders(
            &entries,
            &placeholders,
            name_sort(SortDirection::Ascending),
        )
        .iter()
        .collect::<Vec<_>>();

        let rows: Vec<(String, Option<f32>, bool)> = merged
            .iter()
            .map(|item| match item {
                MergedTransferItem::Entry {
                    entry, transfer, ..
                } => (
                    entry.name().to_string_lossy().into_owned(),
                    transfer.as_ref().and_then(|transfer| transfer.progress),
                    false,
                ),
                MergedTransferItem::Placeholder(placeholder) => {
                    (placeholder.name.clone(), placeholder.progress, true)
                }
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                ("a.bin".to_owned(), None, false),
                ("b.bin".to_owned(), Some(0.4), false),
                ("c.bin".to_owned(), None, false),
                ("d.bin".to_owned(), Some(0.3), true),
                ("e.bin".to_owned(), Some(0.2), false),
            ]
        );
    }

    #[test]
    fn same_name_directory_placeholder_decorates_the_real_directory() {
        // 目录场景(用户报告的形态):真实目录已在列表中且逐步填充。
        let entries: DirectoryEntrySnapshot = vec![entry(
            "/target/Hollow Knight Silksong",
            FileKind::Directory,
            442,
            None,
        )]
        .into();
        let placeholders = [placeholder("Hollow Knight Silksong", true, None)];

        let merged = merge_entries_with_placeholders(
            &entries,
            &placeholders,
            name_sort(SortDirection::Ascending),
        )
        .iter()
        .collect::<Vec<_>>();

        assert_eq!(merged.len(), 1);
        assert!(matches!(
            &merged[0],
            MergedTransferItem::Entry {
                transfer: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn merge_inserts_placeholder_at_sorted_name_position() {
        let entries: DirectoryEntrySnapshot = vec![
            entry("/target/alpha.txt", FileKind::File, 1, None),
            entry("/target/zulu.txt", FileKind::File, 1, None),
        ]
        .into();
        let placeholders = [placeholder("mike.txt", false, Some(0.5))];

        let merged = merge_entries_with_placeholders(
            &entries,
            &placeholders,
            name_sort(SortDirection::Ascending),
        )
        .iter()
        .collect::<Vec<_>>();

        let labels = merged
            .iter()
            .map(|item| match item {
                MergedTransferItem::Entry { entry, .. } => {
                    entry.name().to_string_lossy().into_owned()
                }
                MergedTransferItem::Placeholder(placeholder) => placeholder.name.clone(),
            })
            .collect::<Vec<_>>();
        assert_eq!(labels, ["alpha.txt", "mike.txt", "zulu.txt"]);
    }

    #[test]
    fn merge_respects_descending_direction_and_directories_first() {
        let entries: DirectoryEntrySnapshot = vec![
            entry("/target/b.txt", FileKind::File, 1, None),
            entry("/target/a.txt", FileKind::File, 1, None),
        ]
        .into();
        let placeholders = [placeholder("z.txt", false, None)];

        let merged = merge_entries_with_placeholders(
            &entries,
            &placeholders,
            name_sort(SortDirection::Descending),
        )
        .iter()
        .collect::<Vec<_>>();
        let labels = merged
            .iter()
            .map(|item| match item {
                MergedTransferItem::Entry { entry, .. } => {
                    entry.name().to_string_lossy().into_owned()
                }
                MergedTransferItem::Placeholder(placeholder) => placeholder.name.clone(),
            })
            .collect::<Vec<_>>();
        assert_eq!(labels, ["z.txt", "b.txt", "a.txt"]);

        // dirs_first:目录占位排在任何文件之前,与方向无关。
        let directory_placeholders = [placeholder("z-dir", true, None)];
        let merged = merge_entries_with_placeholders(
            &entries,
            &directory_placeholders,
            TransferSortOptions {
                directories_first: true,
                ..name_sort(SortDirection::Descending)
            },
        )
        .iter()
        .collect::<Vec<_>>();
        assert!(matches!(merged[0], MergedTransferItem::Placeholder(_)));
    }

    #[test]
    fn size_sort_uses_total_bytes_and_modified_sort_defaults_to_enqueue_time() {
        let entries: DirectoryEntrySnapshot = vec![
            entry("/target/small.txt", FileKind::File, 100, None),
            entry("/target/big.txt", FileKind::File, 10_000, None),
        ]
        .into();
        let placeholder = placeholder("incoming.txt", false, None);

        // 占位 total_bytes=500:按 Size 升序落在 small 与 big 之间。
        let size_placeholders = [placeholder.clone()];
        let merged = merge_entries_with_placeholders(
            &entries,
            &size_placeholders,
            TransferSortOptions {
                field: SortField::Size,
                ..name_sort(SortDirection::Ascending)
            },
        )
        .iter()
        .collect::<Vec<_>>();
        let labels = merged
            .iter()
            .map(|item| match item {
                MergedTransferItem::Entry { entry, .. } => {
                    entry.name().to_string_lossy().into_owned()
                }
                MergedTransferItem::Placeholder(placeholder) => placeholder.name.clone(),
            })
            .collect::<Vec<_>>();
        assert_eq!(labels, ["small.txt", "incoming.txt", "big.txt"]);

        // Modified:占位键是入队时刻(晚于条目的旧时间戳),升序排最后。
        let modified = SystemTime::UNIX_EPOCH;
        let old_entries: DirectoryEntrySnapshot = vec![entry(
            "/target/old.txt",
            FileKind::File,
            1,
            Some(modified - std::time::Duration::from_secs(60)),
        )]
        .into();
        let modified_placeholders = [placeholder];
        let merged = merge_entries_with_placeholders(
            &old_entries,
            &modified_placeholders,
            TransferSortOptions {
                field: SortField::Modified,
                ..name_sort(SortDirection::Ascending)
            },
        )
        .iter()
        .collect::<Vec<_>>();
        assert!(matches!(merged[1], MergedTransferItem::Placeholder(_)));
    }

    #[test]
    fn merge_sorts_unordered_placeholders_from_multiple_tasks() {
        // 占位派生自队列任务顺序,彼此无序;合并必须先排序再归并,
        // 否则一批多文件的渲染顺序违反"按名字排在正常位置"。
        let entries: DirectoryEntrySnapshot =
            vec![entry("/target/zulu.txt", FileKind::File, 1, None)].into();
        let placeholders = [
            placeholder("mike.txt", false, None),
            placeholder("alpha.txt", false, None),
            placeholder("bravo.txt", false, None),
        ];

        let merged = merge_entries_with_placeholders(
            &entries,
            &placeholders,
            name_sort(SortDirection::Ascending),
        )
        .iter()
        .collect::<Vec<_>>();

        let labels = merged
            .iter()
            .map(|item| match item {
                MergedTransferItem::Entry { entry, .. } => {
                    entry.name().to_string_lossy().into_owned()
                }
                MergedTransferItem::Placeholder(placeholder) => placeholder.name.clone(),
            })
            .collect::<Vec<_>>();
        assert_eq!(labels, ["alpha.txt", "bravo.txt", "mike.txt", "zulu.txt"]);
    }

    #[test]
    fn same_name_tie_puts_real_entry_before_placeholder() {
        // 重名冲突策略为替换时,占位与真文件同名:同名占位装饰真实行,
        // 不再单独成行(旧行为是两行同名并存整个复制过程)。
        let entries: DirectoryEntrySnapshot =
            vec![entry("/target/dup.txt", FileKind::File, 1, None)].into();
        let placeholders = [placeholder("dup.txt", false, None)];

        let merged = merge_entries_with_placeholders(
            &entries,
            &placeholders,
            name_sort(SortDirection::Ascending),
        )
        .iter()
        .collect::<Vec<_>>();

        assert_eq!(merged.len(), 1);
        assert!(matches!(
            merged[0],
            MergedTransferItem::Entry {
                transfer: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn kind_sort_ranks_directory_placeholder_with_directories() {
        // Kind 排序(不开 dirs_first)下目录占位与目录条目同档,排在文件前。
        let entries: DirectoryEntrySnapshot =
            vec![entry("/target/file.txt", FileKind::File, 1, None)].into();
        let placeholders = [placeholder("incoming", true, None)];

        let merged = merge_entries_with_placeholders(
            &entries,
            &placeholders,
            TransferSortOptions {
                field: SortField::Kind,
                ..name_sort(SortDirection::Ascending)
            },
        )
        .iter()
        .collect::<Vec<_>>();

        assert!(matches!(merged[0], MergedTransferItem::Placeholder(_)));
        assert!(matches!(
            merged[1],
            MergedTransferItem::Entry { transfer: None, .. }
        ));
    }

    fn transfer(target: &str) -> file_operations::QueuedTransfer {
        file_operations::QueuedTransfer::new(PathBuf::from("/source"), PathBuf::from(target))
    }

    /// 入队一个复制，并像执行器开头那样报出每一项（排队中）。
    fn enqueue_transfer(
        queue: &mut FileOperationQueue,
        mut transfers: Vec<file_operations::QueuedTransfer>,
    ) -> u64 {
        for transfer in &mut transfers {
            transfer.conflict_strategy = file_core::TransferConflictStrategy::Fail;
        }
        let queued = transfers
            .iter()
            .enumerate()
            .map(|(index, transfer)| file_operations::TransferEntryChange {
                index,
                snapshot: file_operations::TransferEntrySnapshot {
                    target: transfer.target.clone(),
                    is_directory: false,
                    completed_bytes: None,
                    total_bytes: None,
                    state: file_operations::TransferEntrySnapshotState::Queued,
                },
            })
            .collect();
        let task_id = queue.enqueue(file_operations::QueuedFileOperation::Copy { transfers });
        queue.update_incoming(task_id, queued);
        task_id
    }

    fn enqueue_move(
        queue: &mut FileOperationQueue,
        transfers: Vec<file_operations::QueuedTransfer>,
    ) -> u64 {
        queue.enqueue(file_operations::QueuedFileOperation::Move { transfers })
    }
}
