//! 键盘焦点：控件要的给、交出的收回，Tab 按树的顺序换，对话框开着时只在框里（开时挪进去，关了
//! 还回原处）。

use std::time::Instant;

use super::{Common, Pane};
use crate::tree::NodeId;
use crate::widget::Event;
use crate::App;

impl<A: App> Pane<A> {
    /// 对话框开着时焦点只在框里：刚开时挪进去（第一个能拿焦点的，没有就谁也不给），记下原来在哪；
    /// 关了还回去（原来的还在的话）。开着时框里的交出了焦点（在框里空白处按了一下）就谁也不给，不再拉回第一个。
    pub(super) fn trap_focus(&mut self, common: &mut Common<A>, now: Instant) {
        match self.tree.open_dialog() {
            Some(dialog) => {
                let stray = match self.focused {
                    Some(id) => !self.tree.is_within(id, dialog),
                    None => self.focus_before_dialog.is_none(),
                };
                if stray {
                    self.focus_before_dialog.get_or_insert(self.focused);
                    let first = self.tree.focusable().first().copied();
                    self.set_focus(common, first, now);
                }
            }
            None => {
                if let Some(previous) = self.focus_before_dialog.take() {
                    let previous = previous.filter(|id| self.tree.contains(*id));
                    self.set_focus(common, previous, now);
                }
            }
        }
    }

    /// 照控件的请求换焦点：要的给它，交出的（得是它有焦点才算）收回。
    pub(super) fn settle_focus(&mut self, common: &mut Common<A>, now: Instant) {
        for (id, wanted) in self.tree.take_focus_requests() {
            if !self.tree.contains(id) {
                continue;
            }
            // 对话框开着时框外的要焦点不给：焦点只在框里（描述里说「该有焦点」的列表也一样）。
            let outside = self
                .tree
                .open_dialog()
                .is_some_and(|dialog| !self.tree.is_within(id, dialog));
            if wanted && outside {
                continue;
            }
            if wanted {
                self.set_focus(common, Some(id), now);
            } else if self.focused == Some(id) {
                self.set_focus(common, None, now);
            }
        }
    }

    pub(super) fn set_focus(&mut self, common: &mut Common<A>, next: Option<NodeId>, now: Instant) {
        if self.focused == next {
            return;
        }
        self.access_stale = true;
        if let Some(previous) = std::mem::replace(&mut self.focused, next) {
            self.send(common, previous, &Event::Focused(false), now);
        }
        if let Some(next) = next {
            self.send(common, next, &Event::Focused(true), now);
        }
    }

    /// Tab / Shift+Tab：按树的顺序换到下一个、上一个能拿焦点的控件。
    pub(super) fn cycle_focus(&mut self, common: &mut Common<A>, backwards: bool, now: Instant) {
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
        self.set_focus(common, Some(order[next]), now);
    }
}
