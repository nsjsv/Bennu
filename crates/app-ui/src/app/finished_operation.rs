//! 做完的一件文件操作，带着界面收尾要的几样。几万项的一件，逐个过一遍要一阵，在驱动那边（后台）先备好，界面收到时
//! 只查、不逐个看。

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use file_operations::{
    FileOperationCompletion, FileOperationOutcome, Landing, QueuedFileOperation,
};

use crate::model::PathBatch;

#[derive(Debug, Clone)]
pub(crate) struct FinishedOperation {
    pub(crate) operation: Arc<QueuedFileOperation>,
    pub(crate) completion: FileOperationCompletion,
    /// 动了哪些路径。
    pub(crate) changed: PathBatch,
    /// 做完以后原来的地方没了的那些（删掉、扔进回收站、从回收站拿走）。
    pub(crate) removed: PathBatch,
    /// 结果在哪。
    pub(crate) landing: Landing,
}

impl FinishedOperation {
    pub(crate) fn new(
        operation: Arc<QueuedFileOperation>,
        completion: FileOperationCompletion,
    ) -> Self {
        Self {
            changed: changed_paths(&operation).iter().collect(),
            removed: removed_paths(&operation, &completion),
            landing: match &completion {
                FileOperationCompletion::Succeeded(outcome) => outcome.landing(),
                FileOperationCompletion::Canceled(_)
                | FileOperationCompletion::Failed { .. }
                | FileOperationCompletion::RenameRejected { .. } => Landing::Nowhere,
            },
            operation,
            completion,
        }
    }
}

/// 只算整件做成了的；没做成的从哪断的说不准，整个重读。
fn removed_paths(
    operation: &QueuedFileOperation,
    completion: &FileOperationCompletion,
) -> PathBatch {
    let FileOperationCompletion::Succeeded(outcome) = completion else {
        return PathBatch::default();
    };
    match (operation, outcome) {
        // 放不进回收站的还在原地。
        (QueuedFileOperation::Trash { paths }, FileOperationOutcome::Trash { untrashable, .. }) => {
            let kept = PathBatch::from_iter(untrashable);
            paths.iter().filter(|path| !kept.contains(path)).collect()
        }
        (QueuedFileOperation::DeletePermanently { paths }, _) => paths.iter().collect(),
        (
            QueuedFileOperation::DeleteTrashEntries { entries }
            | QueuedFileOperation::Restore { entries },
            _,
        ) => entries.iter().map(|entry| &entry.trash_path).collect(),
        (_, _) => PathBatch::default(),
    }
}

/// 这个操作动了哪些路径。
fn changed_paths(operation: &QueuedFileOperation) -> Vec<Cow<'_, Path>> {
    fn borrowed<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Vec<Cow<'a, Path>> {
        paths.into_iter().map(Cow::from).collect()
    }
    match operation {
        QueuedFileOperation::Rename { path, .. } => borrowed([path]),
        QueuedFileOperation::BatchRename { items } => borrowed(items.iter().map(|item| &item.from)),
        QueuedFileOperation::CreateDirectory { .. }
        | QueuedFileOperation::CreateEmptyFile { .. } => operation
            .created_path()
            .into_iter()
            .map(Cow::Owned)
            .collect(),
        QueuedFileOperation::CreateDirectories {
            parent,
            gather_sources,
            ..
        } => borrowed([parent].into_iter().chain(gather_sources)),
        QueuedFileOperation::MakeMissingDirectories { directories } => borrowed(directories),
        QueuedFileOperation::Trash { paths } | QueuedFileOperation::DeletePermanently { paths } => {
            borrowed(paths)
        }
        QueuedFileOperation::ChangeTags { paths, .. } => borrowed(&**paths),
        QueuedFileOperation::ReplayTags { changes } => {
            borrowed(changes.iter().map(|change| &change.path))
        }
        QueuedFileOperation::Restore { entries } => {
            borrowed(entries.iter().map(|entry| &entry.original_path))
        }
        QueuedFileOperation::Copy { transfers, .. }
        | QueuedFileOperation::Duplicate { transfers, .. } => {
            borrowed(transfers.iter().map(|transfer| &transfer.target))
        }
        // 以管理员身份看着的不数项数，没有要失效的。
        QueuedFileOperation::AdministratorChange(_) => Vec::new(),
        QueuedFileOperation::Move { transfers, .. }
        | QueuedFileOperation::AdministratorTransfer { transfers, .. } => {
            let sources = transfers.iter().map(|transfer| &transfer.source);
            borrowed(sources.chain(transfers.iter().map(|transfer| &transfer.target)))
        }
        QueuedFileOperation::CreateArchive { request } => vec![Cow::Owned(request.first_file())],
        QueuedFileOperation::ExtractArchive { request } => borrowed([&request.landing_directory]),
        QueuedFileOperation::ExtractArchiveMembers { destination, .. } => borrowed([destination]),
        // 只读：哪个文件夹的内容都没变。
        QueuedFileOperation::CheckArchive { .. } => Vec::new(),
        QueuedFileOperation::Convert { requests } => {
            borrowed(requests.iter().map(|request| &request.source))
        }
        // 命令改了什么不知道，按它在哪个文件夹里执行算。
        QueuedFileOperation::RunCommands { invocations } => {
            borrowed((invocations.iter()).map(|invocation| &invocation.working_directory))
        }
        QueuedFileOperation::GatherSelectionIntoNewFolder { directory, sources } => {
            borrowed([directory].into_iter().chain(sources))
        }
        // 其余新建目录（另几个叶子、中间段）撤销时一并删除。
        QueuedFileOperation::UngatherNewFolder {
            directory,
            restore_targets,
            created_directories,
        } => {
            let created = [directory].into_iter().chain(created_directories);
            borrowed(created.chain(restore_targets))
        }
        QueuedFileOperation::CreateSymbolicLinks { links } => {
            borrowed(links.iter().map(|link| &link.link_path))
        }
        QueuedFileOperation::DeleteTrashEntries { .. } | QueuedFileOperation::EmptyTrash => {
            Vec::new()
        }
    }
}
