//! 文件夹树面板接进程序：面板显示着才有树（关掉就整棵丢掉，不读也不看着）；`update` 出口跟着
//! 活动窗格的当前目录走；列表在后台线程读；展开的文件夹交给窗格同一套目录监视。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::task::Task;
use file_core::HiddenNames;

use super::FileBrowser;
use crate::folder_tree::{tree_root, FolderNode, FolderTree, ListingRequest};
use crate::model::Message;
use crate::right_dock::DockPanel;

#[derive(Debug, Clone)]
pub(crate) enum FolderTreeMessage {
    Listed {
        directory: PathBuf,
        request: u64,
        /// None：读不了。
        folders: Option<Vec<FolderNode>>,
    },
    ExpanderPressed(PathBuf),
    LimitToHomeToggled,
}

impl FileBrowser {
    pub(super) fn handle_folder_tree_message(
        &mut self,
        message: FolderTreeMessage,
    ) -> Task<Message> {
        match message {
            FolderTreeMessage::Listed {
                directory,
                request,
                folders,
            } => {
                if let Some(tree) = self.folder_tree.as_mut() {
                    tree.accept_listing(&directory, request, folders);
                }
            }
            FolderTreeMessage::ExpanderPressed(directory) => {
                if let Some(request) = self
                    .folder_tree
                    .as_mut()
                    .and_then(|tree| tree.toggle(&directory))
                {
                    return list_folders(request);
                }
            }
            FolderTreeMessage::LimitToHomeToggled => {
                self.user_config.folder_tree_limit_to_home =
                    !self.user_config.folder_tree_limit_to_home;
                return self.persist_user_preferences_command();
            }
        }
        Task::none()
    }

    /// `update` 出口：面板没显示就丢掉整棵树；显示着就按当前目录定根、展开到它、隐藏文件开关
    /// 换了重列。
    pub(super) fn sync_folder_tree(&mut self) -> Task<Message> {
        if !self.right_dock.layout().shows(DockPanel::FolderTree) {
            self.folder_tree = None;
            return Task::none();
        }
        let include_hidden = self.options.include_hidden;
        // 搜索结果、回收站、压缩包里面没有能跟的文件夹：树停在原来的地方。
        let followed = self
            .tab()
            .current_directory()
            .filter(|directory| {
                file_core::archive_path_identity(directory)
                    == file_core::ArchivePathIdentity::RealFile
            })
            .map(Path::to_path_buf);
        let limit_to_home = self.user_config.folder_tree_limit_to_home;
        let root = match (&followed, &self.folder_tree) {
            (Some(directory), _) => tree_root(directory, &self.home_dir, limit_to_home),
            (None, Some(tree)) => tree.root().to_path_buf(),
            (None, None) => tree_root(&self.home_dir, &self.home_dir, limit_to_home),
        };
        let tree = match &mut self.folder_tree {
            Some(tree) if tree.root() == root => tree,
            slot => slot.insert(FolderTree::new(root, include_hidden)),
        };
        let mut requests = Vec::from_iter(tree.list_root());
        if tree.include_hidden() != include_hidden {
            requests.extend(tree.relist_all(include_hidden));
        }
        if let Some(directory) = followed.filter(|directory| tree.current() != Some(directory)) {
            requests.extend(tree.follow(&directory));
        }
        Task::batch(requests.into_iter().map(list_folders))
    }

    /// 窗格同一套目录监视报来的变化：树看着这个文件夹时按它重列这一层。
    pub(super) fn accept_folder_tree_changes(
        &mut self,
        changes: &file_core::DirectoryEntryChanges,
    ) -> Task<Message> {
        self.folder_tree
            .as_mut()
            .and_then(|tree| tree.accept_changes(changes))
            .map_or_else(Task::none, list_folders)
    }

    /// 树要看着的文件夹（面板没显示时没有）。
    pub(super) fn folder_tree_watched_directories(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.folder_tree
            .iter()
            .flat_map(|tree| tree.watched_directories().map(Path::to_path_buf))
    }
}

fn list_folders(request: ListingRequest) -> Task<Message> {
    let ListingRequest {
        directory,
        request,
        include_hidden,
    } = request;
    Task::perform(
        async move {
            let reading = directory.clone();
            let read = move || {
                let hidden_names = HiddenNames::of(&reading);
                read_folders(&reading, |name| {
                    include_hidden || !hidden_names.includes(name)
                })
            };
            let folders = tokio::task::spawn_blocking(read).await.ok().flatten();
            (directory, folders)
        },
        move |(directory, folders)| {
            Message::FolderTree(FolderTreeMessage::Listed {
                directory,
                request,
                folders,
            })
        },
    )
}

/// 列一层里 `listed` 的文件夹（指向文件夹的链接也算），按文件区按名字排的顺序。只看目录项的类型，不逐个
/// stat（链接除外），几万个文件的文件夹也快。
pub(super) fn read_folders(
    directory: &Path,
    listed: impl Fn(&OsStr) -> bool,
) -> Option<Vec<FolderNode>> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(directory).ok()?.flatten() {
        let name = entry.file_name();
        if !listed(&name) {
            continue;
        }
        let is_folder = match entry.file_type() {
            Ok(kind) if kind.is_dir() => true,
            Ok(kind) if kind.is_symlink() => {
                std::fs::metadata(entry.path()).is_ok_and(|metadata| metadata.is_dir())
            }
            _ => false,
        };
        if is_folder {
            folders.push((name, entry.path()));
        }
    }
    folders.sort_by(|(left, _), (right, _)| file_core::compare_names(left, right));
    Some(
        folders
            .into_iter()
            .map(|(name, path)| FolderNode {
                name: name.to_string_lossy().into_owned(),
                path,
            })
            .collect(),
    )
}

#[cfg(test)]
#[path = "folder_tree_tests.rs"]
mod tests;
