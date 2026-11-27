//! 以管理员身份看着的文件夹里新建、改名、删除：经 GVfs 的 admin 后端（`desktop_linux::access_*`）。
//! 不进撤销历史（撤销要按路径做，做不了）；删除不进回收站，入队前用户已经确认过。

use std::ffi::OsString;
use std::path::PathBuf;

use desktop_linux::{
    access_create_file, access_make_directory, access_rename_to, FileAccess, FileAccessError,
};
use file_core::{entry_name_candidates, EntryNameKind, FileOperationControls};

use super::administrator_transfer::{delete_tree, scan_tree};
use super::send_file_operation_progress;
use crate::{
    new_directory_name, AdministratorChange, FileOperationCompletion, FileOperationEventSender,
    FileOperationOutcome, FileOperationProgressUpdate, RenameRejection,
};

const ADMINISTRATOR: FileAccess = FileAccess::Administrator;

pub(super) async fn run_administrator_change(
    change: AdministratorChange,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> FileOperationCompletion {
    send_file_operation_progress(output, task_id, FileOperationProgressUpdate::Indeterminate).await;
    if let Err(error) = controls.wait_until_running().await {
        return FileOperationCompletion::from_result(Err(error.to_string()));
    }
    let failed =
        |error: FileAccessError| FileOperationCompletion::from_result(Err(error.to_string()));
    match change {
        AdministratorChange::CreateDirectory { parent } => {
            match create_at_available_name(parent, new_directory_name(), EntryNameKind::Directory)
                .await
            {
                Ok(path) => created(path),
                Err(error) => failed(error),
            }
        }
        AdministratorChange::CreateEmptyFile { parent, name } => {
            match create_at_available_name(parent, name, EntryNameKind::File).await {
                Ok(path) => created(path),
                Err(error) => failed(error),
            }
        }
        AdministratorChange::Rename { path, new_name } => rename(path, new_name).await,
        AdministratorChange::Delete { paths } => {
            let total = paths.len();
            for (index, path) in paths.into_iter().enumerate() {
                if let Err(error) = controls.wait_until_running().await {
                    return FileOperationCompletion::from_result(Err(error.to_string()));
                }
                let deleted = match scan_tree(&path, ADMINISTRATOR).await {
                    Ok(tree) => delete_tree(&path, &tree, ADMINISTRATOR).await,
                    Err(error) => Err(error),
                };
                if let Err(error) = deleted {
                    return failed(error);
                }
                send_file_operation_progress(
                    output,
                    task_id,
                    FileOperationProgressUpdate::IndeterminateItems {
                        completed: index + 1,
                        total,
                    },
                )
                .await;
            }
            FileOperationCompletion::Succeeded(FileOperationOutcome::NoHistory)
        }
    }
}

fn created(path: PathBuf) -> FileOperationCompletion {
    FileOperationCompletion::Succeeded(FileOperationOutcome::AdministratorCreated { path })
}

/// 名字被占用时按「名字 2」续编号（同按路径新建）。
async fn create_at_available_name(
    parent: PathBuf,
    name: String,
    kind: EntryNameKind,
) -> Result<PathBuf, FileAccessError> {
    for candidate in entry_name_candidates(name.as_ref(), kind) {
        let path = parent.join(candidate);
        let made = match kind {
            EntryNameKind::Directory => access_make_directory(path.clone(), ADMINISTRATOR).await,
            EntryNameKind::File => access_create_file(path.clone(), ADMINISTRATOR).await,
        };
        match made {
            Ok(()) => return Ok(path),
            Err(FileAccessError::Exists(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Err(FileAccessError::Exists(
        parent.join(name).display().to_string(),
    ))
}

/// 名字被占用时是「被拒」不是失败：界面重开改名框让用户换个名字（同按路径改名）。
async fn rename(path: PathBuf, new_name: OsString) -> FileOperationCompletion {
    let Some(parent) = path.parent() else {
        return FileOperationCompletion::from_result(Err(format!(
            "{} has no parent folder",
            path.display()
        )));
    };
    let target = parent.join(&new_name);
    match access_rename_to(path.clone(), target.clone(), ADMINISTRATOR).await {
        Ok(()) => FileOperationCompletion::Succeeded(FileOperationOutcome::AdministratorRenamed {
            from: path,
            to: target,
        }),
        Err(FileAccessError::Exists(_)) => FileOperationCompletion::RenameRejected {
            path,
            attempted_name: new_name,
            reason: RenameRejection::NameTaken,
        },
        Err(error) => FileOperationCompletion::from_result(Err(error.to_string())),
    }
}
