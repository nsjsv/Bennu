//! 文件区菜单要的状态：右键菜单打开时算一次，快捷操作面板在选中变了时算一次，同一份。

use std::path::{Path, PathBuf};

use file_core::FileKind;

use crate::app::actions::ActionSubject;
use crate::app::FileBrowser;
use crate::model::{
    file_grouping_entry_visible, BrowserLocation, FileContextMenuState, FileDeleteAction,
    FileMenuPlace, FileMenuTargetKind, SelectionMenuAvailability,
};

impl FileBrowser {
    /// 对选中项的菜单（`path` 是点中的那个，选中已经定好）。右键条目菜单和快捷操作面板都从这里
    /// 拿，两边列出的动作才一定一样。
    pub(in crate::app) fn entry_menu_state(&self, path: PathBuf) -> FileContextMenuState {
        let can_open_as_administrator = self.can_open_as_administrator(&path);
        let can_edit_launcher = self.is_editable_launcher(&path);
        let can_edit_article = self.is_editable_article(&path);
        let can_run = self.is_runnable(&path);
        let can_browse_archive =
            file_core::archive_kind_for_path(&path) == Some(file_core::ArchiveKind::Container);
        FileContextMenuState {
            place: self.file_menu_place(),
            target_kind: self.file_menu_target_kind(&path),
            paste_directory: self.entry_parent_directory(&path),
            target: Some(path),
            selection: SelectionMenuAvailability {
                can_batch_rename: self.batch_rename_available_for_selection(),
                can_create_symlink: !self.selection_traits().some_on_network,
                can_convert: self.selection_traits().some_convertible,
                can_open_as_administrator,
                can_browse_archive,
                can_edit_launcher,
                can_edit_article,
                can_run,
            },
            delete_action: self.file_delete_action_for_selection(),
            // 分组方式入口只属于空白菜单,条目菜单一律不带。
            grouping_entry_visible: false,
            // 解压那一组出不出现:选中的里面有没有压缩包、是不是已经在包里面。
            some_archives: self.selection_traits().some_archives,
            inside_archive: self.current_directory_is_inside_archive(),
            actions: self.applicable_actions(&ActionSubject::Selection),
            tags: self.menu_tags.clone(),
        }
    }

    /// 对文件夹本身的菜单（空白处右键、没选中时的快捷操作面板）。
    pub(in crate::app) fn blank_menu_state(&self, directory: PathBuf) -> FileContextMenuState {
        FileContextMenuState {
            place: self.file_menu_place(),
            target: None,
            target_kind: FileMenuTargetKind::File,
            selection: SelectionMenuAvailability::default(),
            delete_action: FileDeleteAction::MoveToTrash,
            // 按打开菜单那一刻的视图模式定死入口可见性,后续视图
            // 切换不会让已打开的菜单中途长出入口。
            grouping_entry_visible: file_grouping_entry_visible(self.tab().view_mode()),
            some_archives: false,
            inside_archive: self.current_directory_is_inside_archive(),
            actions: self.applicable_actions(&ActionSubject::Folder(directory.clone())),
            paste_directory: directory,
            tags: Default::default(),
        }
    }

    /// 只选了 `path` 这一个，是在原处就能改的文件：回收站、包里、以管理员身份看的都不是。
    pub(in crate::app) fn is_the_only_file_chosen(&self, path: &Path) -> bool {
        self.tab().selected_paths.len() == 1
            && self.followed_entry_kind(path) == Some(FileKind::File)
            && !self.current_directory_is_inside_archive()
            && match self.tab().location {
                BrowserLocation::Directory(_) | BrowserLocation::Search(_) => true,
                BrowserLocation::Trash
                | BrowserLocation::Network(_)
                | BrowserLocation::Administrator(_) => false,
            }
    }

    fn file_menu_target_kind(&self, path: &Path) -> FileMenuTargetKind {
        if self.followed_entry_kind(path) != Some(FileKind::Directory) {
            FileMenuTargetKind::File
        } else if self.sidebar_favorite_exists(path) {
            FileMenuTargetKind::FavoriteFolder
        } else {
            FileMenuTargetKind::Folder
        }
    }

    fn file_menu_place(&self) -> FileMenuPlace {
        match self.tab().location {
            BrowserLocation::Search(_) => FileMenuPlace::SearchResults,
            BrowserLocation::Administrator(_) => FileMenuPlace::Administrator,
            BrowserLocation::Directory(_)
            | BrowserLocation::Trash
            | BrowserLocation::Network(_) => FileMenuPlace::Folder,
        }
    }

    /// 当前用户进不去（读不了或进不了）的真实文件夹；回收站、包里面的不算。
    fn can_open_as_administrator(&self, path: &Path) -> bool {
        matches!(self.tab().location, BrowserLocation::Directory(_))
            && !self.current_directory_is_inside_archive()
            && self.followed_entry_kind(path) == Some(FileKind::Directory)
            && rustix::fs::access(
                path,
                rustix::fs::Access::READ_OK | rustix::fs::Access::EXEC_OK,
            )
            .is_err()
    }
}
