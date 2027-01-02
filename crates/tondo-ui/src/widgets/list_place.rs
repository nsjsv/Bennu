//! 列表滚到了哪，应用拿着（[`List::place`]）：换走了再换回来，列表是新的，照它停在原来的地方。

use std::cell::Cell;
use std::rc::Rc;

use super::motion::key_at;
use super::{CursorDue, List, Look};
use crate::element::Key;
use crate::widget::Change;

/// 一份列表滚到了哪，光标那时在哪一项上。新的是在顶上。换了一种看法，原来滚到的地方就不算数了。
#[derive(Clone, Debug, Default)]
pub struct ListPlace(Rc<Cell<Kept>>);

impl ListPlace {
    /// 回来时选中的是新挑的，不是离开时留下的：看不见就露出来，哪怕碰巧是同一项。
    pub fn show_choice(&self) {
        self.0.set(Kept {
            cursor: None,
            ..self.0.get()
        });
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Kept {
    /// 逻辑像素。
    offset: f64,
    cursor: Option<Key>,
    look: Option<Look>,
}

/// 照记着的停好了没有。
#[derive(Clone, Copy, Default, PartialEq)]
enum Return {
    /// 有了条目才停得住。
    #[default]
    Due,
    /// 条目一批批来，头几批不够长，停不到那里：没人滚开（还在这里）的话，再来了接着停。
    Partly(f64),
    Done,
}

/// 列表手里的那个。
#[derive(Default)]
pub(super) struct Place {
    kept: Option<ListPlace>,
    returning: Return,
}

impl<S: 'static> List<S> {
    /// 从 `place` 记着的地方看起，滚到了哪也记在它里面。换了一个 `place` 是换了一份内容，照新的那个停。光标还在原来那一项
    /// 上，滚在外面也不管它；换了一项的话照旧露出来。
    pub fn place(mut self, place: &ListPlace) -> Self {
        self.place = Place {
            kept: Some(place.clone()),
            returning: Return::Due,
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

    /// 光标从一项换到了另一项：有人在用了，不再往记着的地方停。
    pub(super) fn settle_here(&mut self) {
        self.place.returning = Return::Done;
    }

    /// 排版时调，定滚到哪之前。
    pub(super) fn resume_place(&mut self) {
        let Some(ListPlace(place)) = &self.place.kept else {
            return;
        };
        if self.count == 0 || self.place.returning == Return::Done {
            return;
        }
        if matches!(self.place.returning, Return::Partly(at) if at != self.scroller.heading()) {
            return self.settle_here();
        }
        let kept = place.get();
        if kept.look.is_some_and(|look| look != self.look_shown()) {
            return self.settle_here();
        }
        self.scroller.hold(kept.offset);
        self.cursor_due = match self.cursor_key() {
            Some(cursor) if Some(cursor) == kept.cursor => CursorDue::Shown,
            Some(_) | None => CursorDue::Arriving,
        };
    }

    /// 排版时调，滚到哪定了以后。空着的不记：条目还没来，或者正在重读。
    pub(super) fn keep_place(&mut self) {
        let Some(ListPlace(place)) = &self.place.kept else {
            return;
        };
        if self.count == 0 {
            return;
        }
        if self.place.returning != Return::Done && !self.complete {
            self.place.returning = Return::Partly(self.scroller.heading());
            return;
        }
        place.set(Kept {
            offset: self.scroller.offset(),
            cursor: self.cursor_key(),
            look: Some(self.look_shown()),
        });
        self.place.returning = Return::Done;
    }

    pub(super) fn cursor_key(&self) -> Option<Key> {
        let cursor = self.selection.cursor();
        cursor
            .filter(|&cursor| cursor < self.count)
            .map(|cursor| key_at(self.order.as_ref(), cursor))
    }
}
