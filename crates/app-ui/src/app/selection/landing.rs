//! 一批文件落进一个文件夹：粘贴、拖放、书架、放到另一侧都走这里。界面上只定下做什么、落在哪；包里的分出来、每个
//! 叫什么、撞没撞名在后台算，几万个也不卡界面。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use desktop_linux::FileAccess;
use file_core::{
    archive_path_identity, entry_name_with_suffix, ArchiveMembership, ArchivePathIdentity,
    DirectoryEntry, EntryNameKind, FileKind, TransferConflictItem, TransferConflictStrategy,
};
use file_operations::{QueuedFileOperation, QueuedTransfer, SymbolicLinkCreation, TransferAccess};

use crate::app::FileBrowser;
use crate::commands::transfers_in_conflict;
use crate::model::{
    DirectoryEntrySnapshot, LandingFolder, Message, PendingOperation, PreparedPaths,
    TransferConflictMode,
};
use crate::task::Task;

/// 后台算好的一批。
#[derive(Debug, Clone)]
pub(crate) struct PlannedLanding {
    /// 不用问、直接排进去的：建链接，包里的走提取。重名的都自动续编号。
    pub(super) unasked: Option<QueuedFileOperation>,
    /// 都白挪、都是包里的时没有。
    pub(super) transfers: Option<CheckedTransfers>,
}

/// 复制、移动的一批，查过撞没撞名。
#[derive(Debug, Clone)]
pub(super) struct CheckedTransfers {
    pub(super) mode: TransferConflictMode,
    pub(super) access: TransferAccess,
    pub(super) transfers: Vec<QueuedTransfer>,
    /// 读不到某项源或目标的信息时是错误：无从判断就不能放行入队。
    pub(super) conflicts: Result<Vec<TransferConflictItem>, String>,
}

impl FileBrowser {
    /// 把一组复制 / 移动 / 建链接落到某个文件夹，撞名的随后问。不碰剪贴板状态。目标在压缩包里时什么都不做，返回
    /// None：包只读。
    pub(in crate::app) fn land_operation_in(
        &self,
        target: LandingFolder,
        operation: PendingOperation,
    ) -> Option<Task<Message>> {
        // 以管理员身份看不了包里面。
        if target.access == FileAccess::Own
            && archive_path_identity(&target.directory) != ArchivePathIdentity::RealFile
        {
            return None;
        }
        let listed = self.landing_listing(&target);
        Some(Task::perform(
            plan_landing(target, operation, listed),
            |planned| Message::LandingPlanned(Box::new(planned)),
        ))
    }

    /// 落点正列着的话是它的列表。
    fn landing_listing(&self, target: &LandingFolder) -> Option<DirectoryEntrySnapshot> {
        match target.access {
            FileAccess::Own => self.directory_listing(&target.directory).cloned(),
            FileAccess::Administrator => {
                let tab = self.tab();
                let shown = tab.location.administrator_directory();
                (shown == Some(target.directory.as_path())).then(|| tab.entries.clone())
            }
        }
    }

    pub(in crate::app) fn accept_landing(&mut self, planned: PlannedLanding) -> Task<Message> {
        let unasked = match planned.unasked {
            Some(operation) => self.enqueue_file_operation(operation),
            None => Task::none(),
        };
        let transfers = match planned.transfers {
            Some(CheckedTransfers {
                mode,
                access,
                transfers,
                conflicts,
            }) => {
                let review = conflicts.map(|conflicts| (transfers, conflicts));
                self.accept_transfer_conflict_review(mode, access, review)
            }
            None => Task::none(),
        };
        Task::batch([unasked, transfers])
    }
}

/// `listed` 是落点那个文件夹的列表（正列着的话）。
pub(super) async fn plan_landing(
    target: LandingFolder,
    operation: PendingOperation,
    listed: Option<DirectoryEntrySnapshot>,
) -> PlannedLanding {
    let folder = LandingNames {
        directory: target.directory,
        listed,
    };
    let (mode, sources) = match operation {
        PendingOperation::Copy(sources) => (TransferConflictMode::Copy, sources),
        PendingOperation::Move(sources) => (TransferConflictMode::Move, sources),
        PendingOperation::Link(sources) => return folder.links_to(&sources.paths).await,
    };
    let access = TransferAccess {
        sources: sources.access,
        targets: target.access,
    };
    // 以管理员身份看不了包里面，都是真文件。
    let (members, files) = match sources.access {
        FileAccess::Own => apart_from_archive_members(sources.paths.prepared()),
        FileAccess::Administrator => (Vec::new(), sources.paths.prepared().iter().collect()),
    };
    let transfers = match mode {
        TransferConflictMode::Copy => folder.copies_of(files).await,
        TransferConflictMode::Move => folder.moves_of(files),
    };
    let transfers = if transfers.is_empty() {
        None
    } else {
        Some(CheckedTransfers {
            conflicts: transfers_in_conflict(&transfers, access).await,
            mode,
            access,
            transfers,
        })
    };
    PlannedLanding {
        // 包只读，里面的复制不出、源也删不掉：复制、移动都是提取出来。
        unasked: (!members.is_empty()).then(|| QueuedFileOperation::ExtractArchiveMembers {
            sources: members.into_iter().cloned().collect(),
            destination: folder.directory,
            // 首次入队不带密码:密码错误分类后由弹窗通道补齐重试。
            password: None,
        }),
        transfers,
    }
}

/// 落点文件夹，给落进去的起名。
struct LandingNames {
    directory: PathBuf,
    listed: Option<DirectoryEntrySnapshot>,
}

impl LandingNames {
    /// 移动进来的；白挪的不算。
    fn moves_of(&self, sources: Vec<&PathBuf>) -> Vec<QueuedTransfer> {
        let mut transfers = transfers_into_directory(&self.directory, sources);
        transfers.retain(|transfer| !move_is_no_op(&transfer.source, &self.directory));
        transfers
    }

    /// 复制进来的；原来就在这里的是再来一份副本，不和自己撞名。
    async fn copies_of(&self, sources: Vec<&PathBuf>) -> Vec<QueuedTransfer> {
        let mut transfers = transfers_into_directory(&self.directory, sources);
        for transfer in &mut transfers {
            if transfer.source == transfer.target {
                let kind = self.name_kind(&transfer.source).await;
                *transfer = duplicate_transfer(&transfer.source, &self.directory, kind);
            }
        }
        transfers
    }

    /// 指向包里的链接只会悬空：有包里的时整批不做，不留下只建了一半的。
    async fn links_to(&self, sources: &PreparedPaths) -> PlannedLanding {
        let (members, files) = apart_from_archive_members(sources.prepared());
        let mut links = Vec::with_capacity(files.len());
        for source in files {
            let kind = self.name_kind(source).await;
            links.push(symbolic_link_creation(source, &self.directory, kind));
        }
        PlannedLanding {
            unasked: members
                .is_empty()
                .then_some(QueuedFileOperation::CreateSymbolicLinks { links }),
            transfers: None,
        }
    }

    /// 起副本、链接的名字时目录不拆扩展名。列着的看列表（网络上一个一个读很慢）；读不到的按文件，动手时会报出来。
    async fn name_kind(&self, source: &Path) -> EntryNameKind {
        let listed = self.listed.as_ref().and_then(|listed| {
            let position = listed.position(source)?;
            Some(DirectoryEntry::followed_kind(&listed[position]))
        });
        let kind = match listed {
            Some(kind) => kind,
            None => match tokio::fs::metadata(source).await {
                Ok(metadata) if metadata.is_dir() => FileKind::Directory,
                Ok(_) | Err(_) => FileKind::File,
            },
        };
        EntryNameKind::from(kind)
    }
}

/// 副本传输：首选名 `名字副本(.扩展名)`（英文界面 `名字 copy`），策略 `KeepBoth`——首选名被占用时由复制引擎
/// 续编号（`名字副本 2`），这里不查磁盘。复制副本、同目录粘贴共用。
pub(super) fn duplicate_transfer(
    source: &Path,
    folder: &Path,
    kind: EntryNameKind,
) -> QueuedTransfer {
    let preferred = entry_name_with_suffix(source_name(source), kind, &tr!(" copy"));
    QueuedTransfer {
        conflict_strategy: TransferConflictStrategy::KeepBoth,
        ..QueuedTransfer::new(source.to_path_buf(), folder.join(preferred))
    }
}

/// 单个源的链接：首选名 `名字链接(.扩展名)` 建在 `folder` 里，目标一律绝对路径。右键菜单(建在源旁边)与 Alt
/// 拖放(建在落点)共用；重名由执行端原子创建时续编号，这里不查磁盘。
pub(super) fn symbolic_link_creation(
    source: &Path,
    folder: &Path,
    kind: EntryNameKind,
) -> SymbolicLinkCreation {
    let preferred = entry_name_with_suffix(source_name(source), kind, &tr!(" link"));
    SymbolicLinkCreation {
        link_path: folder.join(preferred),
        name_kind: kind,
        target_path: source.to_path_buf(),
    }
}

fn source_name(source: &Path) -> &std::ffi::OsStr {
    source.file_name().unwrap_or("item".as_ref())
}

/// 分成「包里的」和「真文件」。压缩包本身就是磁盘上的文件，搬的是包，不是包里的东西。
fn apart_from_archive_members(sources: &[PathBuf]) -> (Vec<&PathBuf>, Vec<&PathBuf>) {
    let mut membership = ArchiveMembership::default();
    sources
        .iter()
        .partition(|source| membership.is_inside(source))
}

/// 放进 `directory`，名字沿用源的。同一批里目标重名的后来者目标不变、策略设为 KeepBoth，由引擎提交时续编号——界面
/// 不替它起名。
fn transfers_into_directory(directory: &Path, sources: Vec<&PathBuf>) -> Vec<QueuedTransfer> {
    let mut taken = HashSet::new();
    sources
        .into_iter()
        .map(|source| {
            let target = directory.join(source_name(source));
            let transfer = QueuedTransfer::new(source.clone(), target.clone());
            if taken.insert(target) {
                transfer
            } else {
                QueuedTransfer {
                    conflict_strategy: TransferConflictStrategy::KeepBoth,
                    ..transfer
                }
            }
        })
        .collect()
}

/// 移到 `directory` 是不是白挪：就是它自己、落进自己里面、或者已经在那里了。
fn move_is_no_op(source: &Path, directory: &Path) -> bool {
    directory.starts_with(source) || source.parent() == Some(directory)
}

#[cfg(test)]
#[path = "landing_tests.rs"]
mod tests;
