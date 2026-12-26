//! 对选中的一批动手（删除、复制副本、收进新文件夹、建链接、从回收站拿回来）。动手前要把它们逐个看一遍：拼出路径、
//! 起好名字、分出哪些在网络上，几万个要好几帧。带去后台备好，回来再排进队列，或者先问一句。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use desktop_linux::FileAccess;
use file_core::{EntryNameKind, TrashEntry, TrashRestoreEntry};
use file_operations::{
    new_directory_name, AdministratorTransferKind, QueuedFileOperation, TransferAccess,
};

use super::landing::{duplicate_transfer, symbolic_link_creation};
use crate::app::FileBrowser;
use crate::model::{
    outermost_paths, BrowserLocation, DestructiveActionConfirmation, Message, OperationTargets,
    PathBatch,
};
use crate::task::Task;

#[derive(Debug, Clone)]
pub(crate) enum PlannedOperation {
    Enqueue(QueuedFileOperation),
    /// 回不来的，先问。
    Ask(DestructiveActionConfirmation),
    /// 做不了，说为什么。
    Refuse(String),
}

pub(in crate::app) fn plan_in_background(
    plan: impl FnOnce() -> PlannedOperation + Send + 'static,
) -> Task<Message> {
    Task::perform(async move { plan() }, |planned| {
        Message::OperationPlanned(Box::new(planned))
    })
}

impl FileBrowser {
    pub(in crate::app) fn accept_planned_operation(
        &mut self,
        planned: PlannedOperation,
    ) -> Task<Message> {
        match planned {
            PlannedOperation::Enqueue(operation) => self.enqueue_file_operation(operation),
            PlannedOperation::Ask(confirmation) => {
                self.request_destructive_action_confirmation(confirmation);
                Task::none()
            }
            PlannedOperation::Refuse(reason) => {
                self.show_global_error(reason);
                Task::none()
            }
        }
    }

    /// 「复制副本」:每个选中项在所在父目录原位复制,
    /// 目标名按共享命名规则起名;完成后由 accept_file_operation_finished 选中副本。
    pub(in crate::app) fn duplicate_selected(&mut self) -> Task<Message> {
        let targets = self.operation_targets();
        if targets.is_empty() || self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        let access = self.tab_access();
        plan_in_background(move || {
            let transfers = beside_each(&targets, duplicate_transfer);
            PlannedOperation::Enqueue(match access {
                FileAccess::Own => QueuedFileOperation::Duplicate { transfers },
                // 以管理员身份看着的文件夹里：原地复制一份，同样按名字续编号。
                FileAccess::Administrator => QueuedFileOperation::AdministratorTransfer {
                    kind: AdministratorTransferKind::Copy,
                    transfers,
                    access: TransferAccess {
                        sources: access,
                        targets: access,
                    },
                },
            })
        })
    }

    /// 「创建符号链接」:链接建在各自源父目录,名字按共享命名规则起名,
    /// 目标一律绝对路径;gvfs 等远程挂载路径由菜单 gating 拦下。
    pub(in crate::app) fn create_symlinks_for_selection(&mut self) -> Task<Message> {
        let targets = self.operation_targets();
        if targets.is_empty() || self.tab().location == BrowserLocation::Trash {
            return Task::none();
        }
        plan_in_background(move || {
            let links = beside_each(&targets, symbolic_link_creation);
            PlannedOperation::Enqueue(QueuedFileOperation::CreateSymbolicLinks { links })
        })
    }

    /// 「用选中项新建文件夹」:在活动栏目录下创建「新建文件夹( 2/3…)」,
    /// 把直接在该目录里的选中项整批移入;跨栏选中项留在原地。
    pub(in crate::app) fn new_folder_from_selection(&mut self) -> Task<Message> {
        let Some(directory) = self.keyboard_target_directory() else {
            return Task::none();
        };
        let targets = self.operation_targets().directly_in(&directory);
        if targets.is_empty() {
            return Task::none();
        }
        self.preview_engine.clear_preview();
        self.renaming = None;
        plan_in_background(move || {
            // 首选名被占用时执行端原子创建并续编号（新建文件夹 2、3…），这里不查磁盘。
            PlannedOperation::Enqueue(QueuedFileOperation::GatherSelectionIntoNewFolder {
                directory: directory.join(new_directory_name()),
                sources: targets.paths(),
            })
        })
    }

    pub(in crate::app) fn trash_selected(&mut self) -> Task<Message> {
        if self.tab().location == BrowserLocation::Trash {
            return self.delete_selected_trash_entries();
        }
        if self.tab_access() == FileAccess::Administrator {
            return self.delete_selected_permanently();
        }
        let targets = self.operation_targets();
        if targets.is_empty() {
            return Task::none();
        }
        let network_mounts = self.network_mounts();
        plan_in_background(move || plan_trash(outermost_paths(targets.paths()), &network_mounts))
    }

    pub(in crate::app) fn trash_explicit_paths(&mut self, paths: Vec<PathBuf>) -> Task<Message> {
        if paths.is_empty() {
            return Task::none();
        }
        let network_mounts = self.network_mounts();
        plan_in_background(move || plan_trash(paths, &network_mounts))
    }

    /// Shift+删除:跳过回收站直接永久删除,仍走破坏性操作确认框。以管理员身份看着的文件夹里
    /// 没有回收站，删除都走这里。
    pub(in crate::app) fn delete_selected_permanently(&mut self) -> Task<Message> {
        let targets = self.operation_targets();
        if targets.is_empty() {
            return Task::none();
        }
        let access = self.tab_access();
        plan_in_background(move || {
            let paths = outermost_paths(targets.paths());
            PlannedOperation::Ask(match access {
                FileAccess::Own => DestructiveActionConfirmation::DeletePermanently { paths },
                FileAccess::Administrator => {
                    DestructiveActionConfirmation::DeleteAsAdministrator { paths }
                }
            })
        })
    }

    pub(in crate::app) fn restore_selected(&mut self) -> Task<Message> {
        if self.tab().location != BrowserLocation::Trash {
            return Task::none();
        }
        self.plan_for_trash_entries(|entries| {
            PlannedOperation::Enqueue(QueuedFileOperation::Restore { entries })
        })
    }

    fn delete_selected_trash_entries(&mut self) -> Task<Message> {
        self.plan_for_trash_entries(|entries| {
            PlannedOperation::Ask(DestructiveActionConfirmation::DeleteTrashEntries { entries })
        })
    }

    fn plan_for_trash_entries(
        &self,
        plan: impl FnOnce(Vec<TrashRestoreEntry>) -> PlannedOperation + Send + 'static,
    ) -> Task<Message> {
        let targets = self.operation_targets();
        // 还没读完时没有快照。
        let Some(trash) = self
            .trash_refresh
            .snapshot()
            .filter(|_| !targets.is_empty())
        else {
            return Task::none();
        };
        let trashed = Arc::clone(&trash.entries);
        plan_in_background(move || plan(chosen_in_trash(&targets, &trashed)))
    }
}

/// 在每一个旁边再做一个（副本、链接）。
fn beside_each<T>(
    targets: &OperationTargets,
    make: impl Fn(&Path, &Path, EntryNameKind) -> T,
) -> Vec<T> {
    targets
        .entries()
        .filter_map(|entry| {
            // 根目录没有旁边。
            let folder = entry.path().parent()?;
            let kind = EntryNameKind::from(entry.followed_kind());
            Some(make(entry.path(), folder, kind))
        })
        .collect()
}

/// 网络上的没有回收站，问一句直接删。
fn plan_trash(paths: Vec<PathBuf>, network_mounts: &[PathBuf]) -> PlannedOperation {
    let on_network = |path: &PathBuf| network_mounts.iter().any(|mount| path.starts_with(mount));
    let remote = paths.iter().filter(|path| on_network(path)).count();
    if remote == 0 {
        PlannedOperation::Enqueue(QueuedFileOperation::Trash { paths })
    } else if remote == paths.len() {
        PlannedOperation::Ask(DestructiveActionConfirmation::DeletePermanently { paths })
    } else {
        PlannedOperation::Refuse(tr!(
            "Delete local and remote items separately so local files can use Trash"
        ))
    }
}

fn chosen_in_trash(targets: &OperationTargets, trashed: &[TrashEntry]) -> Vec<TrashRestoreEntry> {
    let chosen = PathBatch::from_iter(targets.entries().map(|entry| entry.path()));
    trashed
        .iter()
        .filter(|entry| chosen.contains(&entry.trash_path))
        .map(TrashEntry::restore_entry)
        .collect()
}
