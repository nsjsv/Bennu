use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use super::entry_moves::{
    move_without_replacing, no_replace_rename_error, park_at_temporary_name, EntryFilesystem,
    SystemEntryFilesystem, UnrestoredEntry,
};
use crate::entry_naming::validate_entry_name;
use crate::FileError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchRenameItem {
    pub from: PathBuf,
    pub to: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedBatchRename {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// 改名的一步，数字是第几项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenameStep {
    /// 直接改成新名。
    Rename(usize),
    /// 先挪到临时名，把自己的名字让出来。
    Park(usize),
    /// 从临时名改成新名。
    Land(usize),
}

/// 做完的一步，回滚时倒着走回去。
struct FinishedStep {
    item: usize,
    from: PathBuf,
    to: PathBuf,
}

/// 返回的按改名的先后：谁让出名字谁在前，绕成一圈的挨着。
pub async fn batch_rename_paths(
    items: Vec<BatchRenameItem>,
) -> Result<Vec<CompletedBatchRename>, FileError> {
    // 校验、改名与回滚都是同步文件系统调用,整批放进一个阻塞任务;
    // 逐个 tokio::fs 调用只会多出线程切换。
    super::run_blocking(move || run_batch_rename(&mut SystemEntryFilesystem, items)).await
}

/// 文件系统操作经 `EntryFilesystem` 注入:回滚失败只会在"第 k 次改名失败"时出现,
/// 真实文件系统无法在两次改名之间确定性地制造,测试经同一接口注入,正式与测试
/// 共用全部执行和回滚逻辑。
fn run_batch_rename(
    filesystem: &mut impl EntryFilesystem,
    items: Vec<BatchRenameItem>,
) -> Result<Vec<CompletedBatchRename>, FileError> {
    validate_batch_rename_items(&items)?;
    let moving = items
        .into_iter()
        .filter(|item| item.from != item.to)
        .collect::<Vec<_>>();
    let holders = name_holders(filesystem, &moving)?;
    let order = rename_order(&holders);
    execute_batch_rename(filesystem, &moving, &order)?;

    let mut moving: Vec<_> = moving.into_iter().map(Some).collect();
    let landed = order.into_iter().filter_map(|step| match step {
        RenameStep::Rename(item) | RenameStep::Land(item) => Some(item),
        RenameStep::Park(_) => None,
    });
    Ok(landed
        .map(|item| {
            let BatchRenameItem { from, to } = moving[item].take().expect("每一项只落名一次");
            CompletedBatchRename { from, to }
        })
        .collect())
}

/// 每一步都是不覆盖的落名。用户的文件随时都叫原名或新名,最多一项在临时名上:途中断电、断网、被杀掉,不会留下
/// 一堆认不出来的文件。
fn execute_batch_rename(
    filesystem: &mut impl EntryFilesystem,
    items: &[BatchRenameItem],
    order: &[RenameStep],
) -> Result<(), FileError> {
    let mut finished = Vec::with_capacity(order.len());
    let mut parked = None;
    for step in order {
        let moved = match *step {
            RenameStep::Park(item) => {
                let from = items[item].from.clone();
                park_source(filesystem, &from).map(|temporary| {
                    parked = Some(temporary.clone());
                    (item, from, temporary)
                })
            }
            RenameStep::Rename(item) => {
                rename_item(filesystem, items[item].from.clone(), &items[item].to)
                    .map(|(from, to)| (item, from, to))
            }
            RenameStep::Land(item) => {
                let temporary = parked.take().expect("先挪到临时名才有落名这一步");
                rename_item(filesystem, temporary, &items[item].to)
                    .map(|(from, to)| (item, from, to))
            }
        };
        match moved {
            Ok((item, from, to)) => finished.push(FinishedStep { item, from, to }),
            Err(cause) => {
                let unrestored = roll_back(filesystem, items, finished);
                return Err(batch_rename_failure(cause, unrestored));
            }
        }
    }
    Ok(())
}

fn rename_item(
    filesystem: &mut impl EntryFilesystem,
    from: PathBuf,
    to: &Path,
) -> Result<(PathBuf, PathBuf), FileError> {
    match move_without_replacing(filesystem, &from, to) {
        Ok(()) => Ok((from, to.to_path_buf())),
        Err(error) => Err(no_replace_rename_error(error, &from, to)),
    }
}

/// `holders[i]` 是占着第 i 项新名字的那一项,要等它先挪走。每一项最多等一项,顺着找下去不是到头就是绕回来:
/// 到头的倒着改就行;绕成一圈的(互换、环形、只改大小写)先把绕回来的那一项挪到临时名,圈里别的改完它再落名。
fn rename_order(holders: &[Option<usize>]) -> Vec<RenameStep> {
    let mut order = Vec::with_capacity(holders.len());
    let mut queued = vec![false; holders.len()];
    for start in 0..holders.len() {
        let mut waiting = Vec::new();
        let mut next = Some(start);
        while let Some(item) = next.filter(|&item| !queued[item]) {
            queued[item] = true;
            waiting.push(item);
            next = holders[item];
        }
        let looped = next.filter(|item| waiting.contains(item));
        order.extend(looped.map(RenameStep::Park));
        order.extend(waiting.into_iter().rev().map(|item| {
            if looped == Some(item) {
                RenameStep::Land(item)
            } else {
                RenameStep::Rename(item)
            }
        }));
    }
    order
}

/// 回滚全部成功时用户的文件都已回到原名,只需报告最初的失败。
fn batch_rename_failure(cause: FileError, unrestored: Vec<UnrestoredEntry>) -> FileError {
    if unrestored.is_empty() {
        cause
    } else {
        FileError::EntryMovesIncomplete {
            cause: Box::new(cause),
            unrestored,
            leftover_entries: Vec::new(),
        }
    }
}

/// 名字和路径在边界上校验一次。
fn validate_batch_rename_items(items: &[BatchRenameItem]) -> Result<(), FileError> {
    let mut sources = HashSet::new();
    let mut targets = HashSet::new();
    for item in items {
        let Some(parent) = item.from.parent() else {
            return Err(invalid_batch_rename_input(
                &item.from,
                "source path has no parent",
            ));
        };
        if item.to.parent() != Some(parent) {
            return Err(invalid_batch_rename_input(
                &item.to,
                "target must stay in the source directory",
            ));
        }
        // 取最后一个路径成分而不是 file_name():后者遇到 ".." 返回 None,会被报成空名。
        let target_name = item
            .to
            .components()
            .next_back()
            .map_or(OsStr::new(""), |component| component.as_os_str());
        validate_entry_name(target_name).map_err(|reason| FileError::InvalidEntryName {
            name: target_name.to_os_string(),
            reason,
        })?;
        if !sources.insert(&item.from) {
            return Err(invalid_batch_rename_input(
                &item.from,
                "source appears more than once",
            ));
        }
        if !targets.insert(&item.to) {
            return Err(invalid_batch_rename_input(
                &item.to,
                "target appears more than once",
            ));
        }
    }

    Ok(())
}

/// 每一项的新名字现在被本批哪一项占着。占着的不是本批要挪走的,这里就报已占用,一项都不改;途中才冒出来的由
/// no-replace 改名挡住。
fn name_holders(
    filesystem: &mut impl EntryFilesystem,
    moving: &[BatchRenameItem],
) -> Result<Vec<Option<usize>>, FileError> {
    let mut by_path = HashMap::new();
    let mut by_object = HashMap::new();
    for (index, item) in moving.iter().enumerate() {
        let identity =
            filesystem
                .object_identity(&item.from)
                .map_err(|source| FileError::Metadata {
                    path: item.from.clone(),
                    source,
                })?;
        by_path.insert(item.from.as_path(), index);
        by_object.insert(identity, index);
    }
    moving
        .iter()
        .map(|item| {
            if let Some(&holder) = by_path.get(item.to.as_path()) {
                return Ok(Some(holder));
            }
            // 按对象身份再认一次:大小写不敏感的文件系统上,新旧名字只差大小写时指向同一个对象。同一对象的另一个
            // 硬链接名也在这里放行,落名时 no-replace 撞上,回滚并按已占用报告。
            match filesystem.object_identity(&item.to) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Ok(occupant) => match by_object.get(&occupant) {
                    Some(&holder) => Ok(Some(holder)),
                    None => Err(FileError::EntryNameTaken {
                        path: item.to.clone(),
                    }),
                },
                Err(source) => Err(FileError::Metadata {
                    path: item.to.clone(),
                    source,
                }),
            }
        })
        .collect()
}

fn park_source(filesystem: &mut impl EntryFilesystem, source: &Path) -> Result<PathBuf, FileError> {
    let directory = source
        .parent()
        .expect("validated batch rename paths have a parent directory");
    park_at_temporary_name(filesystem, source, directory)
}

/// 做完的步骤倒着走回去,要回的名字正好依次空出来。放回原名同样不覆盖:回不去的(原名在此期间被别处占用)留在
/// 此刻的名字上并报告。
fn roll_back(
    filesystem: &mut impl EntryFilesystem,
    items: &[BatchRenameItem],
    finished: Vec<FinishedStep>,
) -> Vec<UnrestoredEntry> {
    let mut unrestored = Vec::new();
    let mut stuck = HashSet::new();
    for FinishedStep { item, from, to } in finished.into_iter().rev() {
        if stuck.contains(&item) {
            continue;
        }
        if let Err(error) = move_without_replacing(filesystem, &to, &from) {
            stuck.insert(item);
            unrestored.push(UnrestoredEntry {
                original: items[item].from.clone(),
                error: no_replace_rename_error(error, &to, &from),
                current: to,
            });
        }
    }
    unrestored
}

fn invalid_batch_rename_input(path: &Path, message: &'static str) -> FileError {
    FileError::InvalidInput {
        path: path.to_path_buf(),
        message: message.to_owned(),
    }
}

#[cfg(test)]
#[path = "batch_rename_tests.rs"]
mod tests;
