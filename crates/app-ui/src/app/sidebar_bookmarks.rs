use std::path::{Path, PathBuf};

use crate::task::Task;
use file_core::FileKind;

use super::FileBrowser;
use crate::model::{Message, SidebarBookmarkDropSlot, SidebarLocation, SidebarLocationKind};
use bennu_sidebar::sidebar_favorite_configs;

#[cfg(test)]
mod tests;

impl FileBrowser {
    /// 拖动开始时定下：只拖了一个还没收藏的文件夹，这次拖动才能在收藏区插成新收藏。
    /// 已收藏的拖过来，收藏行只当目录，不出插入线。
    pub(super) fn new_favorite_from_drag(&self, sources: &[PathBuf]) -> Option<PathBuf> {
        match sources {
            [source] if self.makes_new_favorite(source) => Some(source.clone()),
            _ => None,
        }
    }

    /// Tondo 画的窗口里自己拖着的（现在这个标签选中的那些，见 `accept_files_dropped`）能不能在收藏的缝里插成新
    /// 收藏：和 [`Self::new_favorite_from_drag`] 一样，只拖了一个还没收藏的文件夹。
    pub(crate) fn own_drag_makes_favorite(&self) -> bool {
        let selected = &self.tab().selected_paths;
        selected.len() == 1
            && selected
                .iter()
                .next()
                .is_some_and(|path| self.makes_new_favorite(path))
    }

    fn makes_new_favorite(&self, path: &Path) -> bool {
        self.followed_entry_kind(path) == Some(FileKind::Directory)
            && !self.sidebar_favorite_exists(path)
    }

    /// 右键「加入收藏夹」：加到最后。
    pub(super) fn add_sidebar_bookmark(&mut self, path: PathBuf) -> Task<Message> {
        let index = self.sidebar_favorite_locations().len();
        self.insert_sidebar_bookmark(SidebarBookmarkDropSlot::Insert { index }, path)
    }

    pub(super) fn insert_sidebar_bookmark(
        &mut self,
        slot: SidebarBookmarkDropSlot,
        source: PathBuf,
    ) -> Task<Message> {
        if self.sidebar_favorite_exists(&source) {
            return Task::none();
        }

        let mut favorites = self.sidebar_favorite_locations();
        let location = SidebarLocation {
            label: sidebar_bookmark_label(&source),
            path: source,
            kind: SidebarLocationKind::Bookmark,
        };
        match slot {
            SidebarBookmarkDropSlot::Insert { index } => {
                favorites.insert(index.min(favorites.len()), location)
            }
        }
        self.replace_sidebar_favorites(favorites);
        self.save_sidebar_favorites()
    }

    pub(super) fn delete_sidebar_bookmark(&mut self, path: PathBuf) -> Task<Message> {
        if !self.sidebar_favorite_exists(&path) {
            return Task::none();
        }

        let favorites = self
            .sidebar_favorite_locations()
            .into_iter()
            .filter(|location| location.path != path)
            .collect::<Vec<_>>();
        self.replace_sidebar_favorites(favorites);
        self.save_sidebar_favorites()
    }

    pub(super) fn sidebar_favorite_locations(&self) -> Vec<SidebarLocation> {
        self.sidebar_locations
            .iter()
            .filter(|location| location.kind.is_user_favorite())
            .cloned()
            .collect()
    }

    /// 收藏换成 `paths` 的先后。
    pub(super) fn arrange_favorites(&mut self, paths: &[PathBuf]) -> Task<Message> {
        let mut favorites = self.sidebar_favorite_locations();
        favorites.sort_by_key(|location| paths.iter().position(|path| *path == location.path));
        self.replace_sidebar_favorites(favorites);
        self.save_sidebar_favorites()
    }

    fn replace_sidebar_favorites(&mut self, favorites: Vec<SidebarLocation>) {
        let mut locations = self
            .sidebar_locations
            .iter()
            .filter(|location| !location.kind.is_user_favorite())
            .cloned()
            .collect::<Vec<_>>();
        locations.extend(favorites);
        self.sidebar_locations = locations;
    }

    fn save_sidebar_favorites(&mut self) -> Task<Message> {
        let favorites = self.sidebar_favorite_locations();
        self.user_config.sidebar_favorites = Some(sidebar_favorite_configs(&favorites));
        self.persist_user_preferences_command()
    }

    pub(super) fn sidebar_favorite_exists(&self, path: &Path) -> bool {
        self.sidebar_locations
            .iter()
            .any(|location| location.kind.is_user_favorite() && location.path == path)
    }
}

fn sidebar_bookmark_label(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}
