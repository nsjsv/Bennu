//! 地址栏里点开一个箭头：列着左边那一段里的文件夹，去旁边的不用先退回上一级。点开时才读，读到以前先说正在读。

use std::path::{Path, PathBuf};

use file_core::HiddenNames;

use super::folder_tree::read_folders;
use super::FileBrowser;
use crate::folder_tree::FolderNode;
use crate::model::Message;
use crate::task::Task;

/// 最近点开的那一段里有什么。
pub(crate) struct CrumbFolders {
    parent: PathBuf,
    listed: ListedFolders,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListedFolders {
    Reading,
    Unreadable,
    Folders(Vec<FolderNode>),
}

impl FileBrowser {
    /// 点开了 `parent` 后面的箭头，正看着的是它里面的 `here`。再点开时先照上次读到的列着。
    pub(super) fn open_crumb_folders(&mut self, parent: PathBuf, here: PathBuf) -> Task<Message> {
        if *self.crumb_folders(&parent) == ListedFolders::Reading {
            self.crumb_folders = Some(CrumbFolders {
                parent: parent.clone(),
                listed: ListedFolders::Reading,
            });
        }
        let include_hidden = self.options.include_hidden;
        Task::perform(
            async move {
                let reading = parent.clone();
                let read = move || {
                    let hidden_names = HiddenNames::of(&reading);
                    read_folders(&reading, |name| {
                        include_hidden
                            || !hidden_names.includes(name)
                            || here.file_name() == Some(name)
                    })
                };
                let folders = tokio::task::spawn_blocking(read).await;
                (parent, folders.expect("读文件夹不会崩"))
            },
            |(parent, folders)| Message::CrumbFoldersRead(parent, folders),
        )
    }

    /// 读到了；这中间又点开了别的就不要了。
    pub(super) fn accept_crumb_folders(
        &mut self,
        parent: PathBuf,
        folders: Option<Vec<FolderNode>>,
    ) {
        let opened = self.crumb_folders.as_mut();
        if let Some(opened) = opened.filter(|opened| opened.parent == parent) {
            opened.listed = folders.map_or(ListedFolders::Unreadable, ListedFolders::Folders);
        }
    }

    pub(crate) fn crumb_folders(&self, parent: &Path) -> &ListedFolders {
        match &self.crumb_folders {
            Some(opened) if opened.parent == parent => &opened.listed,
            Some(_) | None => &ListedFolders::Reading,
        }
    }
}
