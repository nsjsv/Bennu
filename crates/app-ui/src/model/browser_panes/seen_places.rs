//! 一个标签里各处的列表滚到了哪。换了地方、切走了标签，回来时列表是新的，照这里停在原来的地方（B-95）。
//! 只在这次运行里记。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use tondo_ui::ListPlace;

use crate::model::{BrowserLocation, LocationKey};

/// 哪一份列表：看的是哪，是不是分栏里的一栏（行高、排法不一样，各记各的）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SeenList {
    at: LocationKey,
    column: bool,
}

/// 头一次问起就从顶上记起；描述界面时也要问，所以里面能改。
#[derive(Debug, Clone, Default)]
pub(crate) struct SeenPlaces(RefCell<HashMap<SeenList, ListPlace>>);

impl SeenPlaces {
    pub(crate) fn list(&self, location: &BrowserLocation) -> ListPlace {
        self.of(location.key(), false)
    }

    /// 分栏里 `directory` 那一栏。
    pub(crate) fn column(&self, directory: &Path) -> ListPlace {
        self.of(LocationKey::Directory(directory.to_path_buf()), true)
    }

    fn of(&self, at: LocationKey, column: bool) -> ListPlace {
        let mut places = self.0.borrow_mut();
        places.entry(SeenList { at, column }).or_default().clone()
    }

    /// 下次去 `location` 从头看。
    pub(crate) fn forget(&mut self, location: &LocationKey) {
        self.0.get_mut().retain(|list, _| list.at != *location);
    }
}
