//! 自己窗口里拖出来的这一次：起拖时记下拖的是哪些、从哪来。拖着的时候标签会换、文件夹会打开、选中会变，放不放得进、
//! 放下时怎么读，都看这里，不看现在选中了什么。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use desktop_linux::FileAccess;
use file_core::{archive_path_identity, ArchivePathIdentity, DirectoryEntry, FileKind};
use tondo::{DragOrigin, Transfer, TransferKinds};

use crate::app::FileBrowser;
use crate::model::{outermost_paths, BrowserPaneId};

pub(crate) struct OwnDrag {
    from: DragSource,
    paths: HashSet<PathBuf>,
    /// 它们原来就在的文件夹。
    folders: HashSet<PathBuf>,
    /// 只拖着一个文件夹时是它：能插成新收藏。
    pub(super) lone_folder: Option<PathBuf>,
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
}

fn lone_folder(only: &DirectoryEntry) -> Option<PathBuf> {
    (only.followed_kind() == FileKind::Directory).then(|| only.path().to_path_buf())
}

/// 这些文件原来在哪几个文件夹里。挨着的多半在同一个里，先去掉重的再记。
fn folders_holding(paths: &[PathBuf]) -> HashSet<PathBuf> {
    let mut folders: Vec<&Path> = paths.iter().filter_map(|path| path.parent()).collect();
    folders.dedup_by_key(|folder| folder.as_os_str());
    folders.into_iter().map(Path::to_path_buf).collect()
}

#[cfg(test)]
fn listed_entry(path: &Path) -> DirectoryEntry {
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
    /// 从 `pane` 拖走这些文件。
    pub(crate) fn drag_from_pane(&mut self, pane: BrowserPaneId, paths: Vec<PathBuf>) -> Transfer {
        let paths = outermost_paths(paths);
        let folders = folders_holding(&paths);
        let location = &self.pane_tab(pane).location;
        let from = if location.administrator_directory().is_some() {
            DragSource::Administrator
        } else if folders
            .iter()
            .any(|folder| archive_path_identity(folder) != ArchivePathIdentity::RealFile)
        {
            DragSource::ArchiveMembers
        } else {
            DragSource::Files
        };
        let lone_folder = match paths.as_slice() {
            [path] if self.followed_entry_kind(path) == Some(FileKind::Directory) => {
                Some(path.clone())
            }
            _ => None,
        };
        self.begin_own_drag(from, paths, folders, lone_folder)
    }

    /// 从书架上拖走全部；书架展开着的那一列收起来，不挡着要放的地方。
    pub(crate) fn drag_shelf(&mut self) -> Transfer {
        let paths: Vec<PathBuf> = self.shelf.paths().collect();
        let lone_folder = match self.shelf.items() {
            [only] => lone_folder(only),
            _ => None,
        };
        self.shelf.close();
        let folders = folders_holding(&paths);
        self.begin_own_drag(DragSource::Shelf, paths, folders, lone_folder)
    }

    /// 从书架上只拖走这一个。
    pub(crate) fn drag_off_shelf(&mut self, item: &DirectoryEntry) -> Transfer {
        let lone_folder = lone_folder(item);
        let paths = vec![item.path().to_path_buf()];
        self.shelf.close();
        let folders = folders_holding(&paths);
        self.begin_own_drag(DragSource::Shelf, paths, folders, lone_folder)
    }

    fn begin_own_drag(
        &mut self,
        from: DragSource,
        paths: Vec<PathBuf>,
        folders: HashSet<PathBuf>,
        lone_folder: Option<PathBuf>,
    ) -> Transfer {
        let uris = desktop_linux::file_uris(&paths);
        self.own_drag = Some(OwnDrag {
            from,
            paths: paths.into_iter().collect(),
            folders,
            lone_folder,
        });
        match from {
            DragSource::Files | DragSource::Shelf => Transfer::Files(uris),
            DragSource::ArchiveMembers | DragSource::Administrator => Transfer::OwnFiles(uris),
        }
    }

    /// 自己拖着的放不放得进 `directory`：放进它们自己、它们里面不行；全都原来就在那里的白挪，也不行。拖着停在每一行
    /// 上都问，所以按 `directory` 往上查，不逐个看拖着的。没记着的是拖着一段字，哪个文件夹都放不进。
    pub(crate) fn own_drag_fits_into(&self, directory: &Path) -> bool {
        self.own_drag.as_ref().is_some_and(|drag| {
            let inside = directory
                .ancestors()
                .any(|ancestor| drag.paths.contains(ancestor));
            !inside && drag.folders.iter().any(|folder| folder != directory)
        })
    }

    /// 自己拖着的能不能在收藏的缝里插成新收藏：只拖了一个还没收藏的文件夹。
    pub(crate) fn own_drag_makes_favorite(&self) -> bool {
        let lone = self
            .own_drag
            .as_ref()
            .and_then(|drag| drag.lone_folder.as_ref());
        lone.is_some_and(|folder| !self.sidebar_favorite_exists(folder))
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
