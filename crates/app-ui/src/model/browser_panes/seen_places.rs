//! 一个标签里去过的各处离开时是什么样：列表滚到了哪，选中着什么。换了地方、切走了标签，回来时照这里接着（B-95）。
//! 只在这次运行里记。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tondo_ui::ListPlace;

use super::SelectedPaths;
use crate::model::{BrowserLocation, LocationKey};

/// 哪一份列表：看的是哪，是不是分栏里的一栏（行高、排法不一样，各记各的）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SeenList {
    at: LocationKey,
    column: bool,
}

/// 离开一个文件夹时选中着什么。
#[derive(Debug, Clone)]
pub(super) struct LeftSelection {
    pub(super) focus: Option<PathBuf>,
    pub(super) paths: SelectedPaths,
    pub(super) anchor: Option<PathBuf>,
    /// 点名列出来的（隐藏的也列）：选中的可能就是它。
    pub(super) revealed: Option<PathBuf>,
    /// 分栏里开到了哪，选中的在这几栏里。
    pub(super) open_column: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SeenPlaces {
    /// 头一次问起就从顶上记起；描述界面时也要问，所以里面能改。
    lists: RefCell<HashMap<SeenList, ListPlace>>,
    selections: HashMap<LocationKey, LeftSelection>,
}

impl SeenPlaces {
    pub(crate) fn list(&self, location: &BrowserLocation) -> ListPlace {
        self.of(location.key(), false)
    }

    /// 分栏里 `directory` 那一栏。
    pub(crate) fn column(&self, directory: &Path) -> ListPlace {
        self.of(LocationKey::Directory(directory.to_path_buf()), true)
    }

    fn of(&self, at: LocationKey, column: bool) -> ListPlace {
        let mut places = self.lists.borrow_mut();
        places.entry(SeenList { at, column }).or_default().clone()
    }

    pub(super) fn leave(&mut self, location: LocationKey, selection: LeftSelection) {
        self.selections.insert(location, selection);
    }

    /// 回到 `location`：离开时选中的。
    pub(super) fn take_selection(&mut self, location: &LocationKey) -> Option<LeftSelection> {
        self.selections.remove(location)
    }

    /// 下次去 `location` 从头看，什么都不选。
    pub(crate) fn forget(&mut self, location: &LocationKey) {
        self.lists.get_mut().retain(|list, _| list.at != *location);
        self.selections.remove(location);
    }
}
