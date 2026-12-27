use std::path::{Path, PathBuf};

use crate::task::Task;

use super::FileBrowser;
use crate::model::{Message, SidebarBookmarkDropSlot, SidebarLocation, SidebarLocationKind};
use bennu_sidebar::{sidebar_favorite_configs, SidebarSection};

#[cfg(test)]
mod tests;

impl FileBrowser {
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
        // 那一组收着就展开，看得见加到了哪。
        self.user_config
            .sidebar_folded
            .unfold(SidebarSection::Favorites);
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
