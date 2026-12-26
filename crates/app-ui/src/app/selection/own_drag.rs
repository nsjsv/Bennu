//! 自己窗口里拖出来的这一次：起拖时记下拖的是哪些、从哪来。拖着的时候标签会换、文件夹会打开、选中会变，放不放得进、
//! 放下时怎么读，都看这里，不看现在选中了什么。

use std::path::Path;

use desktop_linux::FileAccess;
use file_core::{archive_path_identity, ArchivePathIdentity, DirectoryEntry, FileKind};
use tondo::{DragOrigin, FileAddresses, Transfer, TransferKinds};

use crate::app::FileBrowser;
use crate::model::{BrowserPaneId, DirectoryEntrySnapshot, OperationTargets, PreparedPaths};

pub(crate) struct OwnDrag {
    from: DragSource,
    items: OperationTargets,
    /// 起拖后在后台取。
    pub(super) paths: PreparedPaths,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragSource {
    /// 别的程序照这些路径也打得开。
    Files,
    /// 压缩包里的：别的程序打不开，只有自己窗口里能放。
    ArchiveMembers,
    /// 从以管理员身份看着的文件夹里拖的，要经 admin 后端读，同样只有自己窗口里能放。
    Administrator,
    Shelf,
}

impl OwnDrag {
    /// 源从哪儿读。
    pub(super) fn access(&self) -> FileAccess {
        match self.from {
            DragSource::Administrator => FileAccess::Administrator,
            DragSource::Files | DragSource::ArchiveMembers | DragSource::Shelf => FileAccess::Own,
        }
    }

    /// 只拖着一个文件夹时是它：能插成新收藏。
    pub(super) fn lone_folder(&self) -> Option<&Path> {
        let mut entries = self.items.entries();
        match (entries.next(), entries.next()) {
            (Some(only), None) if only.followed_kind() == FileKind::Directory => Some(only.path()),
            (_, _) => None,
        }
    }

    /// 放不放得进 `directory`：放进它们自己、它们里面不行；全都原来就在那里的白挪，也不行。拖着停在每一行上都问，
    /// 所以按 `directory` 往上查，不逐个看拖着的。
    pub(super) fn fits_into(&self, directory: &Path) -> bool {
        let mut around = directory.ancestors();
        !around.any(|around| self.items.contains(around)) && !self.items.already_in(directory)
    }

    /// 有没有在 `folder` 里面的，或者就是它。
    pub(super) fn takes_from(&self, folder: &Path) -> bool {
        self.items.any_within(folder)
    }

    /// 拖着的第一个原来在哪个文件夹。
    pub(super) fn came_from(&self) -> Option<&Path> {
        self.items.entries().next()?.path().parent()
    }
}

/// `path` 这一个文件，列在它的文件夹里。
#[cfg(test)]
pub(in crate::app) fn listed_file(path: &Path) -> OperationTargets {
    let folder = path.parent().expect("文件都在文件夹里");
    let listing = DirectoryEntrySnapshot::from(vec![listed_entry(path)]);
    OperationTargets::all_of(&listing.in_directory(folder))
}

#[cfg(test)]
pub(in crate::app) fn listed_entry(path: &Path) -> DirectoryEntry {
    let metadata = file_core::EntryMetadata::default();
    DirectoryEntry::new(path.to_path_buf(), FileKind::File, metadata, false)
}

/// 列表里只有 `path` 这一个文件，选着它。
#[cfg(test)]
pub(in crate::app) fn choose_listed_file(browser: &mut FileBrowser, path: &Path) {
    browser.tab_mut().entries = vec![listed_entry(path)].into();
    browser.select_path(path.to_path_buf());
}

impl FileBrowser {
    /// 从 `pane` 拖走这些。
    pub(crate) fn drag_from_pane(
        &mut self,
        pane: BrowserPaneId,
        items: OperationTargets,
    ) -> Transfer {
        let location = &self.pane_tab(pane).location;
        // 搜索结果（混着好几个文件夹的）里没有压缩包里的东西，只看整份是一个目录的。
        let in_archive =
            |directory| archive_path_identity(directory) != ArchivePathIdentity::RealFile;
        let from = if location.administrator_directory().is_some() {
            DragSource::Administrator
        } else if items.listed_directories().any(in_archive) {
            DragSource::ArchiveMembers
        } else {
            DragSource::Files
        };
        self.begin_own_drag(from, items)
    }

    /// 从书架上拖走全部；书架展开着的那一列收起来，不挡着要放的地方。
    pub(crate) fn drag_shelf(&mut self) -> Transfer {
        let items = self.shelf.items().to_vec();
        self.drag_shelved(items)
    }

    /// 从书架上只拖走这一个。
    pub(crate) fn drag_off_shelf(&mut self, item: &DirectoryEntry) -> Transfer {
        self.drag_shelved(vec![item.clone()])
    }

    fn drag_shelved(&mut self, shelved: Vec<DirectoryEntry>) -> Transfer {
        self.shelf.close();
        let items = OperationTargets::all_of(&DirectoryEntrySnapshot::from(shelved));
        self.begin_own_drag(DragSource::Shelf, items)
    }

    fn begin_own_drag(&mut self, from: DragSource, items: OperationTargets) -> Transfer {
        let paths = PreparedPaths::from(items.clone());
        let written = paths.clone();
        let addresses = FileAddresses::written_by(items.len(), move || {
            desktop_linux::file_uris(written.prepared())
        });
        self.own_drag = Some(OwnDrag { from, items, paths });
        match from {
            DragSource::Files | DragSource::Shelf => Transfer::Files(addresses),
            DragSource::ArchiveMembers | DragSource::Administrator => Transfer::OwnFiles(addresses),
        }
    }

    /// 自己拖着的放不放得进 `directory`。没记着的是拖着一段字，哪个文件夹都放不进。
    pub(crate) fn own_drag_fits_into(&self, directory: &Path) -> bool {
        let drag = self.own_drag.as_ref();
        drag.is_some_and(|drag| drag.fits_into(directory))
    }

    /// 自己拖着的能不能在收藏的缝里插成新收藏：只拖了一个还没收藏的文件夹。
    pub(crate) fn own_drag_makes_favorite(&self) -> bool {
        let lone = self.own_drag.as_ref().and_then(OwnDrag::lone_folder);
        lone.is_some_and(|folder| !self.sidebar_favorite_exists(folder))
    }

    /// 刚起拖的那些的路径，交给后台先备好。
    pub(crate) fn dragged_paths(&self) -> PreparedPaths {
        let drag = self.own_drag.as_ref().expect("刚起拖，记下了");
        drag.paths.clone()
    }

    /// 书架收 `origin` 拖来的哪几种：别的程序打不开的（压缩包里的、以管理员身份看着的）离开那里就读不了，不收；从书架上
    /// 拖走的不用再放回来。
    pub(crate) fn shelf_takes(&self, origin: DragOrigin) -> TransferKinds {
        let fits = match origin {
            DragOrigin::OtherApp => true,
            DragOrigin::ThisApp => self
                .own_drag
                .as_ref()
                .is_some_and(|drag| drag.from == DragSource::Files),
        };
        match fits {
            true => TransferKinds::FILES,
            false => TransferKinds::NONE,
        }
    }
}
