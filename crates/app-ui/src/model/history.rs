use std::path::{Path, PathBuf};

use desktop_linux::NetworkNeighborhood;
use file_operations::{path_after_completed_migrations, CompletedPathMigration};

use super::search::SearchRecall;

/// 前进后退历史里的一站：一个文件夹，一次搜索（回去时按记下的意图重搜），局域网里的
/// 一处，或以管理员身份看的文件夹。回收站不进历史。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HistoryEntry {
    Directory(PathBuf),
    Search(SearchRecall),
    Network(NetworkNeighborhood),
    Administrator(PathBuf),
}

impl HistoryEntry {
    /// 会话里只存文件夹：一次搜索存成它的起点文件夹，以管理员身份看的存成那个文件夹（回去时
    /// 按普通文件夹读，没权限就让用户再点「以管理员身份打开」，启动时不弹授权框），局域网不存。
    pub(crate) fn session_directory(&self) -> Option<&Path> {
        match self {
            Self::Directory(directory) | Self::Administrator(directory) => Some(directory),
            Self::Search(recall) => Some(&recall.origin),
            Self::Network(_) => None,
        }
    }

    pub(crate) fn is_directory(&self, directory: &Path) -> bool {
        matches!(self, Self::Directory(entry) if entry == directory)
    }

    /// 这一站是否落在 `subtree` 里（文件夹本身或搜索的起点）。
    pub(crate) fn lies_in(&self, subtree: &Path) -> bool {
        self.session_directory()
            .is_some_and(|directory| directory.starts_with(subtree))
    }

    pub(crate) fn migrate(&mut self, migrations: &[CompletedPathMigration]) {
        match self {
            Self::Directory(directory) | Self::Administrator(directory) => {
                *directory = path_after_completed_migrations(directory, migrations);
            }
            Self::Search(recall) => {
                recall.origin = path_after_completed_migrations(&recall.origin, migrations);
            }
            Self::Network(_) => {}
        }
    }
}
