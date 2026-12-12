//! 键盘焦点：控件要的给、交出的收回，Tab 按树的顺序换，对话框开着时只在框里（开时挪进去，关了
//! 还回原处）。

use std::time::Instant;

use super::Runtime;
use crate::tree::NodeId;
use crate::widget::Event;
use crate::App;

impl<A: App> Runtime<A> {
    /// 对话框开着时焦点只在框里：刚开时挪进去（第一个能拿焦点的，没有就谁也不给），记下原来在哪；
    /// 关了还回去（原来的还在的话）。
    pub(super) fn trap_focus(&mut self, now: Instant) {
        match self.tree.open_dialog() {
            Some(dialog) => {
                let inside = self
                    .focused
                    .is_some_and(|id| self.tree.is_within(id, dialog));
                if !inside {
                    self.focus_before_dialog.get_or_insert(self.focused);
                    let first = self.tree.focusable().first().copied();
                    self.set_focus(first, now);
                }
            }
            None => {
                if let Some(previous) = self.focus_before_dialog.take() {
                    let previous = previous.filter(|id| self.tree.contains(*id));
                    self.set_focus(previous, now);
                }
            }
        }
    }

    /// 照控件的请求换焦点：要的给它，交出的（得是它有焦点才算）收回。
    pub(super) fn settle_focus(&mut self, now: Instant) {
        for (id, wanted) in self.tree.take_focus_requests() {
            if !self.tree.contains(id) {
                continue;
            }
            if wanted {
                self.set_focus(Some(id), now);
            } else if self.focused == Some(id) {
                self.set_focus(None, now);
            }
        }
    }

    pub(super) fn set_focus(&mut self, next: Option<NodeId>, now: Instant) {
        if self.focused == next {
            return;
        }
        if let Some(previous) = std::mem::replace(&mut self.focused, next) {
            self.send(previous, &Event::Focused(false), now);
        }
        if let Some(next) = next {
            self.send(next, &Event::Focused(true), now);
        }
    }

    /// Tab / Shift+Tab：按树的顺序换到下一个、上一个能拿焦点的控件。
    pub(super) fn cycle_focus(&mut self, backwards: bool, now: Instant) {
        let order = self.tree.focusable();
        if order.is_empty() {
            return;
        }
        let current = self
            .focused
            .and_then(|id| order.iter().position(|candidate| *candidate == id));
        let next = match (current, backwards) {
            (Some(index), false) => (index + 1) % order.len(),
            (Some(index), true) => (index + order.len() - 1) % order.len(),
            (None, false) => 0,
            (None, true) => order.len() - 1,
        };
        self.set_focus(Some(order[next]), now);
    }
}
