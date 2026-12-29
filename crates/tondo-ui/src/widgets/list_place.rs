//! 列表滚到了哪，应用拿着（[`List::place`]）：换走了再换回来，列表是新的，照它停在原来的地方。

use std::cell::Cell;
use std::rc::Rc;

use super::{CursorDue, List};
use crate::widget::Change;

/// 一份列表滚到了哪（逻辑像素）。新的是在顶上。
#[derive(Clone, Debug, Default)]
pub struct ListPlace(Rc<Cell<f64>>);

/// 列表手里的那个；`due` 是还没照它停过：有了条目才停得住。
#[derive(Default)]
pub(super) struct Place {
    kept: Option<ListPlace>,
    due: bool,
}

impl<S: 'static> List<S> {
    /// 从 `place` 记着的地方看起，滚到了哪也记在它里面。换了一个 `place` 是换了一份内容，照新的那个停。选中的那一项
    /// 停下来看不见的话照旧露出来。
    pub fn place(mut self, place: &ListPlace) -> Self {
        self.place = Place {
            kept: Some(place.clone()),
            due: true,
        };
        self
    }

    pub(super) fn follow_place(&mut self, incoming: Place) -> Change {
        let same = match (&self.place.kept, &incoming.kept) {
            (Some(ListPlace(kept)), Some(ListPlace(incoming))) => Rc::ptr_eq(kept, incoming),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        if same {
            return Change::NONE;
        }
        self.place = incoming;
        self.cursor_due = CursorDue::Arriving;
        Change::LAYOUT
    }

    /// 排版时调，定滚到哪之前。
    pub(super) fn resume_place(&mut self) {
        if let (true, Some(ListPlace(place))) = (self.place.due && self.count > 0, &self.place.kept)
        {
            self.scroller.hold(place.get());
            self.place.due = false;
        }
    }

    /// 排版时调，滚到哪定了以后。空着的不记：条目还没来，或者正在重读。
    pub(super) fn keep_place(&self) {
        if let (true, Some(ListPlace(place))) = (self.count > 0, &self.place.kept) {
            place.set(self.scroller.offset());
        }
    }
}
