use std::path::{Path, PathBuf};
use std::time::Duration;

use file_core::{ConversionRequest, TrashRestoreEntry};

use crate::formatting::{format_file_size, format_middle_ellipsized_text};
use file_operations::{
    new_directory_name, AdministratorChange, CurrentFileProgress, FileOperationStatus,
    FileOperationTask, QueuedFileOperation, QueuedTransfer,
};

/// 任务行一句话里每个名字最多几个字：一行要放得下「复制 X 到 Y」。
const SUMMARY_NAME_MAX_CHARS: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileOperationPathLines {
    pub(crate) file_name: String,
    pub(crate) original_path: String,
    pub(crate) directory_path: String,
    pub(crate) total_items: usize,
}

/// 队列操作类型属于 file-operations，展示用的路径摘要是界面的事，所以以扩展 trait 提供。
pub(crate) trait OperationPathLines {
    fn path_lines(&self) -> FileOperationPathLines;
}

impl OperationPathLines for QueuedFileOperation {
    fn path_lines(&self) -> FileOperationPathLines {
        match self {
            Self::Rename { path, new_name } => FileOperationPathLines {
                file_name: new_name.to_string_lossy().into_owned(),
                original_path: path_full_text(path),
                directory_path: path_parent_text(path),
                total_items: 1,
            },
            Self::BatchRename { items } => match items.as_slice() {
                [] => FileOperationPathLines::empty(),
                [item, ..] => FileOperationPathLines::from_paths(
                    &item.to,
                    &item.from,
                    parent_path(&item.to),
                    items.len(),
                ),
            },
            Self::CreateDirectory { parent } => {
                created_entry_path_lines(parent, &new_directory_name())
            }
            Self::CreateDirectories { parent, names, .. } => match names.as_slice() {
                [] => FileOperationPathLines::empty(),
                [first, ..] => FileOperationPathLines::from_paths(
                    &parent.join(first),
                    &parent.join(first),
                    parent_path(&parent.join(first)),
                    names.len(),
                ),
            },
            Self::MakeMissingDirectories { directories } => path_lines_from_paths(directories),
            Self::CreateEmptyFile { parent, name } => created_entry_path_lines(parent, name),
            Self::Trash { paths } | Self::DeletePermanently { paths } => {
                path_lines_from_paths(paths)
            }
            Self::ChangeTags { paths, .. } => path_lines_from_paths(paths),
            Self::ReplayTags { changes } => match changes.as_slice() {
                [] => FileOperationPathLines::empty(),
                [first, ..] => FileOperationPathLines::from_paths(
                    &first.path,
                    &first.path,
                    parent_path(&first.path),
                    changes.len(),
                ),
            },
            Self::Restore { entries } | Self::DeleteTrashEntries { entries } => {
                path_lines_from_trash_originals(entries)
            }
            Self::EmptyTrash => FileOperationPathLines {
                file_name: tr!("Trash"),
                original_path: tr!("Trash"),
                directory_path: tr!("Trash"),
                total_items: 1,
            },
            Self::Copy { transfers, .. }
            | Self::Duplicate { transfers, .. }
            | Self::Move { transfers, .. }
            | Self::AdministratorTransfer { transfers, .. } => path_lines_from_transfers(transfers),
            Self::GatherSelectionIntoNewFolder { directory, sources } => {
                path_lines_from_gather(directory, sources)
            }
            Self::UngatherNewFolder {
                directory,
                restore_targets,
                ..
            } => path_lines_from_gather(directory, restore_targets),
            Self::CreateSymbolicLinks { links } => {
                let link_paths = links
                    .iter()
                    .map(|link| link.link_path.clone())
                    .collect::<Vec<_>>();
                path_lines_from_paths(&link_paths)
            }
            Self::CreateArchive { request } => {
                path_lines_from_archive(&request.sources, &request.first_file())
            }
            Self::Convert { requests } => path_lines_from_conversions(requests),
            Self::AdministratorChange(change) => match change {
                AdministratorChange::CreateDirectory { parent } => {
                    created_entry_path_lines(parent, &new_directory_name())
                }
                AdministratorChange::CreateEmptyFile { parent, name } => {
                    created_entry_path_lines(parent, name)
                }
                AdministratorChange::Rename { path, new_name } => FileOperationPathLines {
                    file_name: new_name.to_string_lossy().into_owned(),
                    original_path: path_full_text(path),
                    directory_path: path_parent_text(path),
                    total_items: 1,
                },
                AdministratorChange::Delete { paths } => path_lines_from_paths(paths),
            },
            Self::RunCommands { invocations } => match invocations.as_slice() {
                [] => FileOperationPathLines::empty(),
                [first, ..] => FileOperationPathLines {
                    file_name: Path::new(&first.program)
                        .file_name()
                        .unwrap_or(&first.program)
                        .to_string_lossy()
                        .into_owned(),
                    original_path: std::iter::once(&first.program)
                        .chain(&first.arguments)
                        .map(|word| word.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(" "),
                    directory_path: path_full_text(&first.working_directory),
                    total_items: invocations.len(),
                },
            },
            Self::ExtractArchive { request } => {
                path_lines_from_extracted_archive(&request.archive, &request.landing_directory)
            }
            Self::CheckArchive { request } => {
                path_lines_from_paths(std::slice::from_ref(&request.archive))
            }
            Self::ExtractArchiveMembers {
                sources,
                destination,
                ..
            } => path_lines_from_extracted_archive(
                sources
                    .first()
                    .map(|source| source.as_path())
                    .unwrap_or(destination.as_path()),
                destination,
            ),
        }
    }
}

impl FileOperationPathLines {
    fn from_paths(
        file_name_path: &Path,
        original_path: &Path,
        directory_path: &Path,
        total_items: usize,
    ) -> Self {
        Self {
            file_name: path_label(file_name_path),
            original_path: path_full_text(original_path),
            directory_path: path_full_text(directory_path),
            total_items,
        }
    }

    fn empty() -> Self {
        Self {
            file_name: tr!("No items"),
            original_path: tr!("No items"),
            directory_path: tr!("No items"),
            total_items: 0,
        }
    }
}

/// 任务行的一句话：「复制 report.txt 到 下载」「移动 3 项到 下载」「重命名 a 为 b」。
/// 动作里的一步用动作给的名字（「动作 · 步骤 (2/3)」）开头。
pub(crate) fn task_summary(operation: &QueuedFileOperation, action_label: Option<&str>) -> String {
    let lines = operation.path_lines();
    let name = |text: &str| format_middle_ellipsized_text(text, SUMMARY_NAME_MAX_CHARS);
    let what = match lines.total_items {
        1 => name(&lines.file_name),
        count => tr!("%1 items", count),
    };
    if let Some(label) = action_label {
        return tr!("%1 %2", label, what);
    }
    let title = operation.title();
    match operation {
        QueuedFileOperation::Rename { path, new_name }
        | QueuedFileOperation::AdministratorChange(AdministratorChange::Rename {
            path,
            new_name,
        }) => tr!(
            "Rename %1 to %2",
            name(&path_label(path)),
            name(&new_name.to_string_lossy())
        ),
        QueuedFileOperation::Copy { .. }
        | QueuedFileOperation::Move { .. }
        | QueuedFileOperation::AdministratorTransfer { .. } => tr!(
            "%1 %2 to %3",
            title,
            what,
            name(&path_label(Path::new(&lines.directory_path)))
        ),
        QueuedFileOperation::ExtractArchive { .. }
        | QueuedFileOperation::ExtractArchiveMembers { .. } => tr!(
            "%1 %2 to %3",
            title,
            name(&path_label(Path::new(&lines.original_path))),
            name(&lines.file_name)
        ),
        QueuedFileOperation::EmptyTrash => title,
        _ => tr!("%1 %2", title, what),
    }
}

/// 进度条下面那一行：在做时「已传 / 总量 · 速度 · 还剩多久」，能确定几样说几样；
/// 其它时候说状态（准备中、已暂停、已完成……）。出错的原因另起一行，不在这里。
pub(crate) fn task_detail_text(task: &FileOperationTask) -> String {
    match task.status {
        // 准备中（复制、移动先数一遍时带已扫描的项数）。
        // 跨盘移动拷完以后等目标盘写完：字节数已经满了，不说在干什么像是卡住了。
        FileOperationStatus::Running if task.is_preparing() || task.is_flushing() => {
            task.status_label()
        }
        FileOperationStatus::Running => {
            let parts = [
                progress_amount_text(task),
                task.rate
                    .bytes_per_second()
                    .filter(|speed| *speed > 0)
                    .map(|speed| tr!("%1/s", format_file_size(speed))),
                task.rate.remaining().map(remaining_text),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
            if parts.is_empty() {
                tr!("Processing...")
            } else {
                parts.join(" · ")
            }
        }
        FileOperationStatus::Paused => [Some(task.status_label()), progress_amount_text(task)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · "),
        _ => task.status_label(),
    }
}

/// 已传多少：有字节数说字节，没有就说项数。
pub(crate) fn progress_amount_text(task: &FileOperationTask) -> Option<String> {
    if let Some((completed_bytes, total_bytes)) = task.progress.bytes() {
        return Some(format!(
            "{} / {}",
            format_file_size(completed_bytes),
            format_file_size(total_bytes)
        ));
    }
    task.progress
        .items()
        .map(|(completed_items, total_items)| match total_items {
            Some(total_items) => tr!("%1 / %2 items", completed_items, total_items),
            None => tr!("%1 items", completed_items),
        })
}

/// 粗到分钟就够：剩余时间本来就是估的，秒数一直跳反而看不清。
fn remaining_text(remaining: Duration) -> String {
    let seconds = remaining.as_secs();
    match seconds {
        0..60 => tr!("%1 s left", seconds.max(1)),
        60..3_600 => tr!("%1 min left", seconds.div_ceil(60)),
        _ => tr!("%1 h %2 min left", seconds / 3_600, seconds % 3_600 / 60),
    }
}

pub(crate) fn current_file_size_text(current_file: &CurrentFileProgress) -> String {
    format!(
        "{} / {}",
        format_file_size(current_file.completed_bytes),
        format_file_size(current_file.total_bytes)
    )
}

pub(crate) fn file_operation_copy_text(task: &FileOperationTask) -> String {
    let paths = task.operation.path_lines();
    let progress = progress_amount_text(task).unwrap_or_else(|| {
        task.progress
            .fraction()
            .map(|fraction| format!("{:.0}%", fraction * 100.0))
            .unwrap_or_else(|| tr!("Indeterminate"))
    });
    let mut lines = vec![
        tr!("Task: %1", task.operation.title()),
        tr!("File name: %1", paths.file_name),
        tr!("Items: %1", paths.total_items),
        tr!("Original: %1", paths.original_path),
        tr!("Directory: %1", paths.directory_path),
        tr!("Status: %1", task.status_label()),
        tr!("Progress: %1", progress),
    ];
    if let Some(current_file) = task.progress.current_file() {
        lines.push(tr!(
            "Current file: %1 (%2)",
            current_file.name,
            current_file_size_text(current_file)
        ));
    }
    if let Some(warning) = task.completion_warning.as_deref() {
        lines.push(tr!("Warning: %1", warning));
    }
    if let Some(error) = task.error.as_deref() {
        lines.push(tr!("Error: %1", error));
    }
    lines.join("\n")
}

fn created_entry_path_lines(parent: &Path, name: &str) -> FileOperationPathLines {
    let target = parent.join(name);
    FileOperationPathLines::from_paths(&target, &target, parent, 1)
}

fn path_lines_from_paths(paths: &[PathBuf]) -> FileOperationPathLines {
    match paths {
        [] => FileOperationPathLines::empty(),
        [path, ..] => {
            FileOperationPathLines::from_paths(path, path, parent_path(path), paths.len())
        }
    }
}

fn path_lines_from_transfers(transfers: &[QueuedTransfer]) -> FileOperationPathLines {
    match transfers {
        [] => FileOperationPathLines::empty(),
        [transfer, ..] => FileOperationPathLines::from_paths(
            &transfer.target,
            &transfer.source,
            parent_path(&transfer.target),
            transfers.len(),
        ),
    }
}

fn path_lines_from_gather(directory: &Path, entry_paths: &[PathBuf]) -> FileOperationPathLines {
    match entry_paths {
        [] => FileOperationPathLines::from_paths(directory, directory, parent_path(directory), 1),
        [first, ..] => FileOperationPathLines::from_paths(
            directory,
            first,
            parent_path(directory),
            entry_paths.len(),
        ),
    }
}

fn path_lines_from_archive(sources: &[PathBuf], target: &Path) -> FileOperationPathLines {
    match sources {
        [] => FileOperationPathLines::from_paths(target, target, parent_path(target), 1),
        [source, ..] => {
            FileOperationPathLines::from_paths(target, source, parent_path(target), sources.len())
        }
    }
}

/// 目录写输出放到哪（同复制、移动写目标文件夹）：选了“保存到”就是那个文件夹。
fn path_lines_from_conversions(requests: &[ConversionRequest]) -> FileOperationPathLines {
    match requests {
        [] => FileOperationPathLines::empty(),
        [first, ..] => FileOperationPathLines::from_paths(
            &first.source,
            &first.source,
            first
                .output
                .directory_for(&first.source)
                .unwrap_or_else(|| Path::new(".")),
            requests.len(),
        ),
    }
}

fn path_lines_from_extracted_archive(archive: &Path, destination: &Path) -> FileOperationPathLines {
    FileOperationPathLines::from_paths(destination, archive, parent_path(destination), 1)
}

fn path_lines_from_trash_originals(entries: &[TrashRestoreEntry]) -> FileOperationPathLines {
    match entries {
        [] => FileOperationPathLines::empty(),
        [entry, ..] => FileOperationPathLines::from_paths(
            &entry.original_path,
            &entry.original_path,
            parent_path(&entry.original_path),
            entries.len(),
        ),
    }
}

fn path_label(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn path_full_text(path: &Path) -> String {
    if path.as_os_str().is_empty() {
        ".".to_owned()
    } else {
        path.to_string_lossy().into_owned()
    }
}

fn parent_path(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn path_parent_text(path: &Path) -> String {
    path_full_text(parent_path(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_path_lines_expose_name_original_and_directory() {
        let operation = QueuedFileOperation::Copy {
            transfers: vec![QueuedTransfer::new(
                PathBuf::from("/home/user/report.txt"),
                PathBuf::from("/tmp/report.txt"),
            )],
        };

        let path_lines = operation.path_lines();

        assert_eq!(path_lines.file_name, "report.txt");
        assert_eq!(path_lines.original_path, "/home/user/report.txt");
        assert_eq!(path_lines.directory_path, "/tmp");
        assert_eq!(path_lines.total_items, 1);
    }

    #[test]
    fn conversion_path_lines_show_where_the_output_goes() {
        let request = |output| file_core::ConversionRequest {
            source: PathBuf::from("/home/user/photos/trip.png"),
            target: file_core::ConversionTarget::Image(file_core::ImageTargetFormat::Webp),
            quality: file_core::QualitySpec::Preset(file_core::ConversionQualityPreset::Medium),
            resize: file_core::ResizeSpec::Keep,
            fps_override: None,
            audio_channels: file_core::AudioChannelSpec::Keep,
            edits: file_core::MediaEdits::default(),
            photo_metadata: file_core::PhotoMetadata::Keep,
            output,
            tuning: file_core::EncodeTuning::default(),
            encoders: file_core::ConversionEncoderAvailability::unavailable(),
        };

        let beside = QueuedFileOperation::Convert {
            requests: vec![request(file_core::OutputLocation::BesideSource)],
        }
        .path_lines();
        assert_eq!(beside.original_path, "/home/user/photos/trip.png");
        assert_eq!(beside.directory_path, "/home/user/photos");

        let chosen = QueuedFileOperation::Convert {
            requests: vec![
                request(file_core::OutputLocation::Directory(PathBuf::from(
                    "/home/user/web",
                ))),
                request(file_core::OutputLocation::Directory(PathBuf::from(
                    "/home/user/web",
                ))),
            ],
        }
        .path_lines();
        assert_eq!(chosen.directory_path, "/home/user/web");
        assert_eq!(chosen.total_items, 2);
    }

    #[test]
    fn copied_task_details_keep_full_paths_status_progress_and_error() {
        let long_parent = PathBuf::from(
            "/workspace/destination/another-very-long-directory-name-that-must-remain-complete",
        );
        let mut queue = file_operations::FileOperationQueue::new();
        let task_id = queue.enqueue(QueuedFileOperation::CreateDirectory {
            parent: long_parent.clone(),
        });
        let full_error =
            "a complete diagnostic that is intentionally longer than the task row error limit"
                .repeat(3);
        assert_eq!(
            queue.finish(
                task_id,
                file_operations::FileOperationFinish::Failed(
                    full_error.clone(),
                    &file_operations::FileOperationOutcome::NoHistory
                ),
            ),
            Some(file_operations::FileOperationTerminalStatus::Failed)
        );

        let copied = file_operation_copy_text(&queue.tasks()[0]);

        assert!(copied.contains(long_parent.to_string_lossy().as_ref()));
        assert!(copied.contains("Status: Failed"));
        assert!(copied.contains("Progress: Indeterminate"));
        assert!(copied.contains(&full_error));
        assert!(!copied.contains('…'));
    }

    #[test]
    fn a_task_says_what_it_does_in_one_line() {
        let transfer = |source: &str, target: &str| {
            QueuedTransfer::new(PathBuf::from(source), PathBuf::from(target))
        };
        let copy = QueuedFileOperation::Copy {
            transfers: vec![transfer(
                "/home/a/report.txt",
                "/home/a/Downloads/report.txt",
            )],
        };
        assert_eq!(task_summary(&copy, None), "Copy report.txt to Downloads");
        let moving = QueuedFileOperation::Move {
            transfers: vec![
                transfer("/home/a/one", "/mnt/disk/one"),
                transfer("/home/a/two", "/mnt/disk/two"),
                transfer("/home/a/three", "/mnt/disk/three"),
            ],
        };
        assert_eq!(task_summary(&moving, None), "Move 3 items to disk");
        let rename = QueuedFileOperation::Rename {
            path: PathBuf::from("/home/a/old.txt"),
            new_name: "new.txt".into(),
        };
        assert_eq!(task_summary(&rename, None), "Rename old.txt to new.txt");
        let trash = QueuedFileOperation::Trash {
            paths: vec![PathBuf::from("/home/a/old.txt")],
        };
        assert_eq!(task_summary(&trash, None), "Move to Trash old.txt");
        assert_eq!(
            task_summary(&trash, Some("Tidy up · Move to Trash (1/2)")),
            "Tidy up · Move to Trash (1/2) old.txt"
        );
    }

    #[test]
    fn time_left_is_rounded_to_what_can_be_read_at_a_glance() {
        assert_eq!(remaining_text(Duration::from_millis(300)), "1 s left");
        assert_eq!(remaining_text(Duration::from_secs(42)), "42 s left");
        assert_eq!(remaining_text(Duration::from_secs(61)), "2 min left");
        assert_eq!(
            remaining_text(Duration::from_secs(3_600 + 25 * 60)),
            "1 h 25 min left"
        );
    }

    #[test]
    fn a_paused_task_says_so_before_how_far_it_got() {
        let mut queue = file_operations::FileOperationQueue::new();
        let task_id = queue.enqueue(QueuedFileOperation::CreateDirectory {
            parent: PathBuf::from("/tmp"),
        });
        queue.update_progress(
            task_id,
            file_operations::FileOperationProgressUpdate::Bytes {
                completed_bytes: 1_024,
                total_bytes: 4_096,
                completed_items: 0,
                total_items: Some(1),
            },
        );
        queue.pause(task_id);

        assert_eq!(
            task_detail_text(&queue.tasks()[0]),
            "Paused · 1.0 KiB / 4.0 KiB"
        );
    }

    #[test]
    fn transfer_progress_text_leads_with_items_and_names_the_current_file() {
        let mut queue = file_operations::FileOperationQueue::new();
        let task_id = queue.enqueue(QueuedFileOperation::CreateDirectory {
            parent: PathBuf::from("/tmp"),
        });
        queue.update_progress(
            task_id,
            file_operations::FileOperationProgressUpdate::Transfer {
                completed_items: 508,
                total_items: 2_049,
                bytes: Some((0, 41)),
                current_file: Some(CurrentFileProgress {
                    name: "movie.mkv".to_owned(),
                    completed_bytes: 1_024,
                    total_bytes: 4_096,
                }),
            },
        );
        let task = &queue.tasks()[0];

        // 刚开始：还没有速度和剩余时间，只说传了多少。
        assert_eq!(task_detail_text(task), "0 B / 41 B");
        assert!(
            file_operation_copy_text(task).contains("Current file: movie.mkv (1.0 KiB / 4.0 KiB)")
        );
    }
}
