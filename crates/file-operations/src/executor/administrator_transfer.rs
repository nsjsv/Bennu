//! 一头或两头以管理员身份的复制、移动：经 GVfs 一项一项做（`desktop_linux::access_*`）。不走
//! 普通的复制、移动：那套按路径直接读写，以管理员身份的一头它读写不了。
//!
//! 冲突在入队前问过用户，每项带着答案（和普通复制一样）。合并进已有的文件夹时，里面已有的同名
//! 文件跳过、同名文件夹接着往里合并（和普通复制的合并一样）。
//!
//! 新的完整放好之前不动旧的、不删源：文件先写在旁边的 `.名字.part`，写完才换成正式名；牵涉文件夹的
//! 替换先把整棵新的放在旁边，再把旧的挪开换上去，最后才删旧的。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use desktop_linux::{
    access_copy_file, access_delete, access_entry_info, access_followed_identity,
    access_list_directory, access_make_directory, access_rename_over, access_rename_to,
    AccessEntryInfo, AccessEntryKind, FileAccess, FileAccessError,
};
use file_core::{
    entry_name_candidates, hidden_sibling_path, refuse_mounts_inside, EntryNameKind, FileError,
    FileOperationControls, Refusal, TransferConflictItem, TransferConflictMetadata,
    TransferConflictStrategy, WrittenFilesystems,
};

use super::{progress_due, send_file_operation_progress};
use crate::file_error_text::access_error_text;
use crate::{
    file_error_text, AdministratorTransferKind, FileOperationEventSender, FileOperationOutcome,
    FileOperationProgressUpdate, QueuedTransfer, TransferAccess,
};

/// 一棵树里的一项：相对这一项的根的路径（根本身是空路径），父在子前。
#[derive(Debug, Clone)]
pub(super) struct TreeItem {
    relative: PathBuf,
    info: AccessEntryInfo,
}

impl TreeItem {
    fn is_directory(&self) -> bool {
        self.info.kind == AccessEntryKind::Directory
    }

    fn under(&self, root: &Path) -> PathBuf {
        if self.relative.as_os_str().is_empty() {
            root.to_path_buf()
        } else {
            root.join(&self.relative)
        }
    }

    /// 从清点到 `now` 还是原来那个东西。文件夹只看是不是同一个：里面多了东西，删它时自己会删不掉。
    fn is_still(&self, now: Option<&AccessEntryInfo>) -> bool {
        now.is_some_and(|now| {
            if self.is_directory() {
                now.identity == self.info.identity
            } else {
                *now == self.info
            }
        })
    }
}

pub(super) async fn run_administrator_transfer(
    kind: AdministratorTransferKind,
    transfers: Vec<QueuedTransfer>,
    access: TransferAccess,
    mut controls: FileOperationControls,
    task_id: u64,
    output: &FileOperationEventSender,
) -> Result<FileOperationOutcome, String> {
    let mut planned = Vec::with_capacity(transfers.len());
    for transfer in transfers {
        wait_until_running(&mut controls).await?;
        let tree = scan_tree(&transfer.source, access.sources)
            .await
            .map_err(access_error_text)?;
        planned.push((transfer, tree));
    }
    let progress = TransferProgress::new(
        planned
            .iter()
            .flat_map(|(_, tree)| tree)
            .map(|item| item.info.size)
            .sum(),
        planned.iter().map(|(_, tree)| tree.len()).sum(),
    );
    let mut run = TransferRun {
        kind,
        access,
        controls,
        written: WrittenFilesystems::default(),
        progress,
        task_id,
        output,
    };
    run.report_now().await;
    for (transfer, tree) in planned {
        wait_until_running(&mut run.controls).await?;
        match resolve_landing(&transfer, &tree, access)
            .await
            .map_err(access_error_text)?
        {
            Some(landing) => run.transfer(&transfer.source, &tree, landing).await?,
            None => run.progress.skip(&tree),
        }
    }
    run.report_now().await;
    Ok(FileOperationOutcome::NoHistory)
}

async fn wait_until_running(controls: &mut FileOperationControls) -> Result<(), String> {
    controls
        .wait_until_running()
        .await
        .map_err(|error| file_error_text(&error))
}

/// 入队前的冲突检查：目标已有的每一项，带上两头的样子给对话框。只问还没定策略（`Fail`）
/// 的：带着 `KeepBoth` 入场的（同一批里重名的后来者）已经定了。
pub async fn check_administrator_transfer_conflicts(
    transfers: &[QueuedTransfer],
    access: TransferAccess,
) -> Result<Vec<TransferConflictItem>, String> {
    let mut conflicts = Vec::new();
    for transfer in transfers
        .iter()
        .filter(|transfer| transfer.conflict_strategy == TransferConflictStrategy::Fail)
    {
        let Some(target) = access_entry_info(transfer.target.clone(), access.targets)
            .await
            .map_err(access_error_text)?
        else {
            continue;
        };
        // 源不在了没有冲突要问：做的时候会报。
        let Some(source) = access_entry_info(transfer.source.clone(), access.sources)
            .await
            .map_err(access_error_text)?
        else {
            continue;
        };
        conflicts.push(TransferConflictItem {
            source: transfer.source.clone(),
            target: transfer.target.clone(),
            source_metadata: conflict_metadata(source),
            target_metadata: conflict_metadata(target),
        });
    }
    Ok(conflicts)
}

fn conflict_metadata(info: AccessEntryInfo) -> TransferConflictMetadata {
    TransferConflictMetadata {
        is_directory: info.kind == AccessEntryKind::Directory,
        len: info.size,
        modified: info.modified,
    }
}

/// 整棵树，父在子前。链接按链接本身（拷成链接，不进去）。
pub(super) async fn scan_tree(
    root: &Path,
    access: FileAccess,
) -> Result<Vec<TreeItem>, FileAccessError> {
    let info = access_entry_info(root.to_path_buf(), access)
        .await?
        .ok_or_else(|| {
            failed(FileError::Metadata {
                path: root.to_path_buf(),
                source: std::io::ErrorKind::NotFound.into(),
            })
        })?;
    let mut items = vec![TreeItem {
        relative: PathBuf::new(),
        info,
    }];
    let mut index = 0;
    while index < items.len() {
        if items[index].info.kind == AccessEntryKind::Directory {
            let relative = items[index].relative.clone();
            for (name, info) in access_list_directory(root.join(&relative), access).await? {
                items.push(TreeItem {
                    relative: relative.join(name),
                    info,
                });
            }
        }
        index += 1;
    }
    Ok(items)
}

/// 这一项落到哪儿、怎么落。
enum Landing {
    /// 那个名字空着。
    Free(PathBuf),
    /// 并进已有的文件夹。
    Merge(PathBuf),
    /// 换掉已有的，两头都不是文件夹：改名盖过去，一步换好。
    OverFile(PathBuf),
    /// 换掉已有的，有一头是文件夹：盖不过去，旧的要先挪开。
    OverTree {
        target: PathBuf,
        replaced: Vec<TreeItem>,
    },
}

/// 目标已有时按用户的答案；跳过时是 `None`。做不得的在这里就拒绝，还什么都没动。
///
/// 源和目标是不是同一个、谁在谁里面，按东西认不按路径比：经链接目录、绑定挂载，同一个东西有两条路径，
/// 当成两个去替换、移动，删掉的就是唯一的那一份。
async fn resolve_landing(
    transfer: &QueuedTransfer,
    tree: &[TreeItem],
    access: TransferAccess,
) -> Result<Option<Landing>, FileAccessError> {
    let source = &tree[0];
    let target = &transfer.target;
    let refused = |reason| {
        Err(failed(FileError::Refused {
            path: target.clone(),
            reason,
        }))
    };
    let parent = target.parent().expect("目标都在一个文件夹里");
    let parent = access_followed_identity(parent.to_path_buf(), access.targets).await?;
    if tree
        .iter()
        .any(|item| item.is_directory() && Some(item.info.identity) == parent)
    {
        return refused(Refusal::DirectoryIntoItself);
    }
    let Some(existing) = access_entry_info(target.clone(), access.targets).await? else {
        return Ok(Some(Landing::Free(target.clone())));
    };
    let same_entry = existing.identity == source.info.identity;
    let existing_is_directory = existing.kind == AccessEntryKind::Directory;
    match transfer.conflict_strategy {
        TransferConflictStrategy::Fail => {
            Err(FileAccessError::Exists(target.display().to_string()))
        }
        TransferConflictStrategy::Skip => Ok(None),
        TransferConflictStrategy::KeepBoth => {
            let kind = if source.is_directory() {
                EntryNameKind::Directory
            } else {
                EntryNameKind::File
            };
            let free = first_free_path(target, kind, access.targets).await?;
            Ok(Some(Landing::Free(free)))
        }
        TransferConflictStrategy::Merge | TransferConflictStrategy::Replace if same_entry => {
            refused(Refusal::SameItem)
        }
        TransferConflictStrategy::Merge => Ok((source.is_directory() && existing_is_directory)
            .then(|| Landing::Merge(target.clone()))),
        TransferConflictStrategy::Replace => {
            let replaced = scan_tree(target, access.targets).await?;
            let is_replaced = |identity| replaced.iter().any(|item| item.info.identity == identity);
            if is_replaced(source.info.identity) {
                return refused(Refusal::ReplacingItsSource);
            }
            if source.info.kind == AccessEntryKind::Symlink {
                let leads_to =
                    access_followed_identity(transfer.source.clone(), access.sources).await?;
                if leads_to.is_some_and(is_replaced) {
                    return refused(Refusal::LinkOverWhatItPointsTo);
                }
            }
            if !source.is_directory() && !existing_is_directory {
                return Ok(Some(Landing::OverFile(target.clone())));
            }
            refuse_mounts(target).await?;
            Ok(Some(Landing::OverTree {
                target: target.clone(),
                replaced,
            }))
        }
    }
}

/// `path` 或它编了号的第一个空名。
async fn first_free_path(
    path: &Path,
    kind: EntryNameKind,
    access: FileAccess,
) -> Result<PathBuf, FileAccessError> {
    let name = path.file_name().expect("落的位置都有名字");
    for candidate in entry_name_candidates(name, kind) {
        let candidate = path.with_file_name(candidate);
        if access_entry_info(candidate.clone(), access)
            .await?
            .is_none()
        {
            return Ok(candidate);
        }
    }
    Err(FileAccessError::Exists(path.display().to_string()))
}

fn failed(error: FileError) -> FileAccessError {
    FileAccessError::Failed(file_error_text(&error))
}

async fn refuse_mounts(directory: &Path) -> Result<(), FileAccessError> {
    let path = directory.to_path_buf();
    tokio::task::spawn_blocking(move || {
        refuse_mounts_inside(&path).map_err(|source| failed(FileError::Delete { path, source }))
    })
    .await
    .expect("查挂载表不会崩")
}

/// 并进已有的文件夹时，目标里原来就有的那些。
#[derive(Default)]
struct AlreadyThere {
    /// 两边都是文件夹的：不用建，接着往里放。
    folders: HashSet<PathBuf>,
    /// 撞了名、不拷的；文件夹连同里面的东西。
    left_behind: Vec<PathBuf>,
}

impl AlreadyThere {
    async fn look(
        target: &Path,
        tree: &[TreeItem],
        access: FileAccess,
    ) -> Result<Self, FileAccessError> {
        let mut found = Self::default();
        for item in tree {
            // 装着它的文件夹是新建的，里面不会有。
            let looked_in = item
                .relative
                .parent()
                .is_none_or(|parent| found.folders.contains(parent));
            if !looked_in {
                continue;
            }
            let Some(existing) = access_entry_info(item.under(target), access).await? else {
                continue;
            };
            if item.is_directory()
                && existing.kind == AccessEntryKind::Directory
                && existing.identity != item.info.identity
            {
                found.folders.insert(item.relative.clone());
            } else {
                found.left_behind.push(item.relative.clone());
            }
        }
        Ok(found)
    }

    fn keeps_back(&self, item: &TreeItem) -> bool {
        self.left_behind
            .iter()
            .any(|kept| item.relative.starts_with(kept))
    }

    /// 移动完源里要留着：没拷的，和装着它们的文件夹。
    fn keeps_in_source(&self, item: &TreeItem) -> bool {
        self.keeps_back(item)
            || self
                .left_behind
                .iter()
                .any(|kept| kept.starts_with(&item.relative))
    }
}

/// 一项落好了：改名搬走的源已经不在；拷过去的源还在，没拷的记在里面。
enum Placed {
    Renamed,
    Copied(AlreadyThere),
}

/// 试一次改名：做不成改名（跨文件系统）时是 `None`，这时什么都没动。
fn renamed<T>(attempt: Result<T, FileAccessError>) -> Result<Option<T>, String> {
    match attempt {
        Ok(done) => Ok(Some(done)),
        Err(FileAccessError::NotARename(_)) => Ok(None),
        Err(error) => Err(access_error_text(error)),
    }
}

struct TransferRun<'a> {
    kind: AdministratorTransferKind,
    access: TransferAccess,
    controls: FileOperationControls,
    written: WrittenFilesystems,
    progress: TransferProgress,
    task_id: u64,
    output: &'a FileOperationEventSender,
}

impl TransferRun<'_> {
    async fn transfer(
        &mut self,
        source: &Path,
        tree: &[TreeItem],
        landing: Landing,
    ) -> Result<(), String> {
        match self.place(source, tree, landing).await? {
            Placed::Renamed => self.progress.skip(tree),
            Placed::Copied(already_there) => match self.kind {
                AdministratorTransferKind::Copy => {}
                AdministratorTransferKind::Move => {
                    self.remove_moved(source, tree, &already_there).await?;
                }
            },
        }
        self.report_now().await;
        Ok(())
    }

    async fn place(
        &mut self,
        source: &Path,
        tree: &[TreeItem],
        landing: Landing,
    ) -> Result<Placed, String> {
        let targets = self.access.targets;
        let can_rename = self.kind == AdministratorTransferKind::Move
            && self.access.sources == self.access.targets;
        match landing {
            Landing::Free(target) => {
                if can_rename {
                    let attempt = access_rename_to(source.into(), target.clone(), targets).await;
                    if renamed(attempt)?.is_some() {
                        return Ok(Placed::Renamed);
                    }
                }
                self.copy_tree(source, &target, tree, AlreadyThere::default())
                    .await
            }
            Landing::Merge(target) => {
                let already_there = AlreadyThere::look(&target, tree, targets)
                    .await
                    .map_err(access_error_text)?;
                self.copy_tree(source, &target, tree, already_there).await
            }
            Landing::OverFile(target) => {
                if can_rename {
                    let attempt = access_rename_over(source.into(), target.clone(), targets).await;
                    if renamed(attempt)?.is_some() {
                        return Ok(Placed::Renamed);
                    }
                }
                let part = self.write_part(source, &target, &tree[0]).await?;
                let published = access_rename_over(part.clone(), target, targets).await;
                self.discard_unless_published(part, published).await?;
                Ok(Placed::Copied(AlreadyThere::default()))
            }
            Landing::OverTree { target, replaced } => {
                if can_rename {
                    if let Some(old) = renamed(swap_in(source, &target, targets).await)? {
                        delete_tree(&old, &replaced, targets)
                            .await
                            .map_err(access_error_text)?;
                        return Ok(Placed::Renamed);
                    }
                }
                let old = if tree[0].is_directory() {
                    let staged = hidden_sibling_path(&target, ".part");
                    let staged = first_free_path(&staged, EntryNameKind::Directory, targets)
                        .await
                        .map_err(access_error_text)?;
                    self.swap_in_copied(source, &staged, &target, tree).await?
                } else {
                    let part = self.write_part(source, &target, &tree[0]).await?;
                    let swapped = swap_in(&part, &target, targets).await;
                    self.discard_unless_published(part, swapped).await?
                };
                delete_tree(&old, &replaced, targets)
                    .await
                    .map_err(access_error_text)?;
                Ok(Placed::Copied(AlreadyThere::default()))
            }
        }
    }

    /// 整棵先拷进旁边隐藏的 `staged`，再换掉 `target`，返回旧的现在在哪儿。没换成就把 `staged` 删掉：里面都是这次
    /// 拷过来的，源和旧的都没动。
    async fn swap_in_copied(
        &mut self,
        source: &Path,
        staged: &Path,
        target: &Path,
        tree: &[TreeItem],
    ) -> Result<PathBuf, String> {
        let targets = self.access.targets;
        // 这一步成了，`staged` 才是自己的。
        access_make_directory(staged.into(), targets)
            .await
            .map_err(access_error_text)?;
        let made = AlreadyThere {
            folders: HashSet::from([PathBuf::new()]),
            left_behind: Vec::new(),
        };
        let swapped = match self.copy_tree(source, staged, tree, made).await {
            Ok(_) => swap_in(staged, target, targets)
                .await
                .map_err(access_error_text),
            Err(error) => Err(error),
        };
        if swapped.is_err() {
            // 删不掉时报原来的错：用户要办的是那一件。
            if let Ok(copied) = scan_tree(staged, targets).await {
                let _ = delete_tree(staged, &copied, targets).await;
            }
        }
        swapped
    }

    /// 整棵树拷过去，`already_there` 里的文件夹不用建、撞了名的不拷。
    async fn copy_tree(
        &mut self,
        source_root: &Path,
        target_root: &Path,
        tree: &[TreeItem],
        already_there: AlreadyThere,
    ) -> Result<Placed, String> {
        let targets = self.access.targets;
        for item in tree {
            wait_until_running(&mut self.controls).await?;
            if already_there.keeps_back(item) {
                self.progress.skip(std::slice::from_ref(item));
                continue;
            }
            let target = item.under(target_root);
            if already_there.folders.contains(&item.relative) {
                self.progress.finish_item(0);
            } else if item.is_directory() {
                access_make_directory(target, targets)
                    .await
                    .map_err(access_error_text)?;
                self.progress.finish_item(0);
            } else {
                let part = self
                    .write_part(&item.under(source_root), &target, item)
                    .await?;
                let published = access_rename_to(part.clone(), target, targets).await;
                self.discard_unless_published(part, published).await?;
            }
        }
        Ok(Placed::Copied(already_there))
    }

    /// 把一个文件或链接写进 `target` 旁边的 `.名字.part`，返回写在哪儿；没写完就删掉。
    async fn write_part(
        &mut self,
        source: &Path,
        target: &Path,
        item: &TreeItem,
    ) -> Result<PathBuf, String> {
        let wanted = hidden_sibling_path(target, ".part");
        let directory = target.parent().expect("目标都在一个文件夹里");
        self.written
            .watch(directory)
            .map_err(|error| format!("{}: {error}", directory.display()))?;
        for name in
            entry_name_candidates(wanted.file_name().expect("刚起的名字"), EntryNameKind::File)
        {
            let part = wanted.with_file_name(name);
            match self.copy_file(source, &part).await {
                Ok(()) => {
                    self.progress.finish_item(item.info.size);
                    return Ok(part);
                }
                // 别人的、上次留下的，不碰。
                Err(FileAccessError::Exists(_)) => {}
                Err(error) => {
                    return self.discard_unless_published(part, Err(error)).await;
                }
            }
        }
        Err(access_error_text(FileAccessError::Exists(
            wanted.display().to_string(),
        )))
    }

    async fn copy_file(&mut self, source: &Path, target: &Path) -> Result<(), FileAccessError> {
        let copied = Arc::new(AtomicU64::new(0));
        let reported = copied.clone();
        let copying = access_copy_file(
            (source.to_path_buf(), self.access.sources),
            (target.to_path_buf(), self.access.targets),
            move |bytes| reported.store(bytes, Ordering::Relaxed),
            self.controls.cancellation_token(),
        );
        tokio::pin!(copying);
        let mut ticker = tokio::time::interval(file_core::PROGRESS_REPORT_INTERVAL);
        loop {
            tokio::select! {
                finished = &mut copying => return finished,
                _ = ticker.tick() => {
                    self.progress.current_file_bytes = copied.load(Ordering::Relaxed);
                    self.progress.report_when_due(self.task_id, self.output).await;
                }
            }
        }
    }

    /// 没换成正式名的 `.part` 是自己建的，删掉。删不掉时报原来的错：用户要办的是那一件。
    async fn discard_unless_published<T>(
        &self,
        part: PathBuf,
        published: Result<T, FileAccessError>,
    ) -> Result<T, String> {
        if published.is_err() {
            let _ = access_delete(part, self.access.targets).await;
        }
        published.map_err(access_error_text)
    }

    /// 移动里拷过去的，删掉源。先等写的都到盘上，再看一遍源：从清点到现在变过的话，拷过去的可能是旧
    /// 内容，源一个不删。
    async fn remove_moved(
        &mut self,
        source: &Path,
        tree: &[TreeItem],
        already_there: &AlreadyThere,
    ) -> Result<(), String> {
        self.written
            .flush(&mut self.controls)
            .await
            .map_err(|error| file_error_text(&error))?;
        let sources = self.access.sources;
        let now = scan_tree(source, sources)
            .await
            .map_err(access_error_text)?
            .into_iter()
            .map(|item| (item.relative, item.info))
            .collect::<HashMap<_, _>>();
        let moved = tree
            .iter()
            .filter(|item| !already_there.keeps_in_source(item))
            .cloned()
            .collect::<Vec<_>>();
        if let Some(changed) = moved
            .iter()
            .find(|item| !item.is_still(now.get(&item.relative)))
        {
            return Err(format!(
                "{} changed while it was being moved; it was copied and the original was kept",
                changed.under(source).display()
            ));
        }
        if moved.len() < tree.len() || !tree[0].is_directory() {
            return delete_tree(source, &moved, sources)
                .await
                .map_err(access_error_text);
        }
        remove_whole_tree(source, tree, sources, &mut self.controls).await
    }

    async fn report_now(&mut self) {
        self.progress.report(self.task_id, self.output).await;
    }
}

/// 旧的挪成旁边的 `.名字.replaced`，`placed` 改名成正式名，返回旧的现在在哪儿；换不上去就把旧的放回来。
async fn swap_in(
    placed: &Path,
    target: &Path,
    access: FileAccess,
) -> Result<PathBuf, FileAccessError> {
    let old = hidden_sibling_path(target, ".replaced");
    let old = first_free_path(&old, EntryNameKind::Directory, access).await?;
    access_rename_to(target.into(), old.clone(), access).await?;
    if let Err(error) = access_rename_to(placed.into(), target.into(), access).await {
        return match access_rename_to(old.clone(), target.into(), access).await {
            Ok(()) => Err(error),
            Err(stuck) => Err(FileAccessError::Failed(format!(
                "{error}; {} is now at {}: {stuck}",
                target.display(),
                old.display()
            ))),
        };
    }
    Ok(old)
}

/// 全搬走了的文件夹：先一步改成隐藏名、写到盘上，再删，不会剩下半个看着正常的源——再移动一次时选了替换，半个的会把
/// 那边完整的换掉。没删干净（移动期间又有了新的）就改回原名。
async fn remove_whole_tree(
    source: &Path,
    tree: &[TreeItem],
    access: FileAccess,
    controls: &mut FileOperationControls,
) -> Result<(), String> {
    let aside = hidden_sibling_path(source, ".moved");
    let aside = first_free_path(&aside, EntryNameKind::Directory, access)
        .await
        .map_err(access_error_text)?;
    if access_rename_to(source.into(), aside.clone(), access)
        .await
        .is_err()
    {
        // 装着它的文件夹不让改名：就地删里面的，删不掉的由它报。
        return delete_tree(source, tree, access)
            .await
            .map_err(access_error_text);
    }
    let removed = match written_down(&aside, controls).await {
        Ok(()) => delete_tree(&aside, tree, access)
            .await
            .map_err(access_error_text),
        Err(error) => Err(file_error_text(&error)),
    };
    let Err(error) = removed else {
        return Ok(());
    };
    match access_rename_to(aside.clone(), source.into(), access).await {
        Ok(()) => Err(error),
        Err(stuck) => Err(format!(
            "{error}; {} is now at {}: {}",
            source.display(),
            aside.display(),
            access_error_text(stuck)
        )),
    }
}

/// 等 `path` 这个名字写到盘上。
async fn written_down(path: &Path, controls: &mut FileOperationControls) -> Result<(), FileError> {
    let named = WrittenFilesystems::default();
    let folder = path.parent().expect("改得了名的都在一个文件夹里");
    named.watch(folder).map_err(|source| FileError::Flush {
        path: folder.to_path_buf(),
        source,
    })?;
    named.flush(controls).await
}

/// 删掉整棵树，子在父前。里面挂着别的盘就一个不删。
pub(super) async fn delete_tree(
    root: &Path,
    tree: &[TreeItem],
    access: FileAccess,
) -> Result<(), FileAccessError> {
    let only_a_file =
        matches!(tree, [root] if root.relative.as_os_str().is_empty() && !root.is_directory());
    if !only_a_file {
        refuse_mounts(root).await?;
    }
    for item in tree.iter().rev() {
        access_delete(item.under(root), access).await?;
    }
    Ok(())
}

struct TransferProgress {
    total_bytes: u64,
    total_items: usize,
    finished_bytes: u64,
    finished_items: usize,
    current_file_bytes: u64,
    last_sent_at: Option<Instant>,
}

impl TransferProgress {
    fn new(total_bytes: u64, total_items: usize) -> Self {
        Self {
            total_bytes,
            total_items,
            finished_bytes: 0,
            finished_items: 0,
            current_file_bytes: 0,
            last_sent_at: None,
        }
    }

    fn finish_item(&mut self, bytes: u64) {
        self.finished_bytes += bytes;
        self.finished_items += 1;
        self.current_file_bytes = 0;
    }

    /// 跳过的、一次改名就搬完的：算作做完，进度条照样走到头。
    fn skip(&mut self, items: &[TreeItem]) {
        for item in items {
            self.finish_item(item.info.size);
        }
    }

    async fn report_when_due(&mut self, task_id: u64, output: &FileOperationEventSender) {
        if progress_due(self.last_sent_at, Instant::now()) {
            self.report(task_id, output).await;
        }
    }

    async fn report(&mut self, task_id: u64, output: &FileOperationEventSender) {
        self.last_sent_at = Some(Instant::now());
        send_file_operation_progress(
            output,
            task_id,
            FileOperationProgressUpdate::Bytes {
                completed_bytes: (self.finished_bytes + self.current_file_bytes)
                    .min(self.total_bytes),
                total_bytes: self.total_bytes,
                completed_items: self.finished_items,
                total_items: Some(self.total_items),
            },
        )
        .await;
    }
}

#[cfg(test)]
#[path = "administrator_transfer_tests.rs"]
mod tests;
