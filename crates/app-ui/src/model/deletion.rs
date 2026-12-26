//! 删除：删到哪里去，动手前要问的。

use std::path::PathBuf;

use file_core::TrashRestoreEntry;

#[derive(Debug, Clone)]
pub(crate) enum DestructiveActionConfirmation {
    DeleteTrashEntries {
        entries: Vec<TrashRestoreEntry>,
    },
    DeletePermanently {
        paths: Vec<PathBuf>,
    },
    /// 以管理员身份看着的文件夹里删：没有回收站，直接删掉。
    DeleteAsAdministrator {
        paths: Vec<PathBuf>,
    },
    DeleteUntrashable {
        paths: Vec<PathBuf>,
    },
    EmptyTrash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileDeleteAction {
    MoveToTrash,
    DeletePermanently,
    MixedSelection,
}

impl FileDeleteAction {
    pub(crate) fn label(self) -> String {
        match self {
            Self::MoveToTrash => tr!("Move to Trash"),
            Self::DeletePermanently => tr!("Delete Permanently"),
            Self::MixedSelection => tr!("Delete"),
        }
    }
}
