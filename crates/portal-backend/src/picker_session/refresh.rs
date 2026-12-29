//! 看着的文件夹里有变化就重读（文件夹监视、F5）。正在看的文件夹和展开的文件夹（多栏各栏）
//! 都算；回收站、搜索结果不监视。重读不清列表：结果回来时整个换掉，还在的条目照旧选中。

use std::path::{Path, PathBuf};

use super::{DirectoryListing, PickerLocation, PickerSession, SessionEffect};

impl PickerSession {
    /// 要监视的文件夹：正在看的，和内容已经读到的展开文件夹（还在读的没什么可更新）。
    pub(crate) fn watched_directories(&self) -> Vec<PathBuf> {
        let mut directories: Vec<PathBuf> = self
            .current_directory()
            .map(Path::to_path_buf)
            .into_iter()
            .collect();
        directories.extend(
            self.expansions
                .iter()
                .filter(|(_, state)| matches!(state.listing, DirectoryListing::Ready(_)))
                .map(|(directory, _)| directory.clone()),
        );
        directories
    }

    /// 监视到 `directory` 里有变化：它还在看着就重读它。
    pub(super) fn directory_changed(&mut self, directory: PathBuf) -> SessionEffect {
        let watched = self.current_directory() == Some(directory.as_path())
            || self
                .expansions
                .get(&directory)
                .is_some_and(|state| matches!(state.listing, DirectoryListing::Ready(_)));
        if !watched {
            return SessionEffect::None;
        }
        SessionEffect::Rescan(vec![PickerLocation::Directory(directory)])
    }

    /// F5：正在看的位置和展开的文件夹全部重读，上次没读成的也再读一次。
    pub(super) fn refresh_pressed(&mut self) -> SessionEffect {
        let mut locations = vec![self.location.clone()];
        locations.extend(
            self.expansions
                .iter()
                .filter(|(_, state)| !matches!(state.listing, DirectoryListing::Pending))
                .map(|(directory, _)| PickerLocation::Directory(directory.clone())),
        );
        SessionEffect::Rescan(locations)
    }
}
