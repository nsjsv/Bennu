//! 键盘焦点：控件要的给、交出的收回，Tab 按树的顺序换，对话框开着时只在框里（开时挪进去，关了
//! 还回原处）。用键盘挪的焦点显出来（窗口里那一块悬停底挪过去，浮层里的控件照悬停那样画），挪到滚出去的地方时
//! 滚过去；指针一按、一挪到别的控件上就藏起来，悬停底回去跟着指针。

use std::time::Instant;

use tondo::{Key, KeyInput};

use super::{Common, Pane};
use crate::tree::NodeId;
use crate::widget::{Event, Pressed, Status};
use crate::App;

/// 最近是谁在操作窗口。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Driver {
    Keys,
    Pointer,
}

/// 显出来的焦点挪进滚动区时，四周留这么多（逻辑像素）一起露出来：悬停底包着控件的那一圈不被裁掉。
pub(crate) const REVEAL_MARGIN: f32 = 12.0;

impl<A: App> Pane<A> {
    /// 对话框开着时焦点只在框里：刚开时挪进去（第一个能拿焦点的，没有就谁也不给），记下原来在哪；
    /// 关了还回去（原来的还在的话）。开着时框里的交出了焦点（在框里空白处按了一下）就谁也不给，不再拉回第一个。
    /// 这样挪的焦点不显：用户没挪过它，回车照旧是对话框的确定。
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
                    self.show_focus(common, false, now);
                    self.set_focus(common, first, now);
                }
            }
            None => {
                if let Some(previous) = self.focus_before_dialog.take() {
                    let previous = previous.filter(|id| self.tree.contains(*id));
                    self.show_focus(common, false, now);
                    self.set_focus(common, previous, now);
                }
            }
        }
    }

    /// 照控件的请求换焦点：要的给它，交出的（得是它有焦点才算）收回。按键以后要的显出来。
    pub(super) fn settle_focus(&mut self, common: &mut Common<A>, now: Instant) {
        // 要重排的先不找：现在标着的可能是正要换走的那一页。
        if self.keyboard_due && !self.tree.needs_layout() {
            self.keyboard_due = !self.tree.want_keyboard_target();
        }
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
                if self.driver == Driver::Keys {
                    self.show_focus(common, true, now);
                }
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
        let before = self.shown_path();
        if let Some(previous) = std::mem::replace(&mut self.focused, next) {
            self.send(common, previous, &Event::Focused(false), now);
        }
        if let Some(next) = next {
            // 等着的时候用户自己点了别处：不再抢。
            self.keyboard_due = false;
            self.send(common, next, &Event::Focused(true), now);
        }
        self.reshow(common, before, now);
    }

    /// 焦点的样子显出来、藏起来。
    fn show_focus(&mut self, common: &mut Common<A>, shown: bool, now: Instant) {
        if self.focus_shown == shown {
            return;
        }
        let before = self.shown_path();
        self.focus_shown = shown;
        self.reshow(common, before, now);
    }

    /// 焦点显着的那一串：根到显着焦点的控件。和悬停一样整串都收到 [`Event::ShowFocus`]（包着图标按钮的提示
    /// 也出来）。
    pub(super) fn shown_path(&self) -> Vec<NodeId> {
        self.shown_focus()
            .map(|id| self.tree.path_to(id))
            .unwrap_or_default()
    }

    /// 显着焦点的那一串从 `before` 换成了现在的：离开的收到藏起来，进来的收到显出来，排完版滚到看得见。拿着
    /// 焦点的控件被拿掉了（重新描述、列表滚走）也要调：还在的祖先（包着它的提示）收到藏起来。
    pub(super) fn reshow(&mut self, common: &mut Common<A>, before: Vec<NodeId>, now: Instant) {
        let after = self.shown_path();
        for id in before.iter().filter(|id| !after.contains(id)) {
            if self.tree.contains(*id) {
                self.send(common, *id, &Event::ShowFocus(false), now);
            }
        }
        for id in after.iter().filter(|id| !before.contains(id)) {
            self.send(common, *id, &Event::ShowFocus(true), now);
        }
        self.reveal_pending |= !after.is_empty() && after != before;
    }

    /// 排完版以后：焦点显出来、挪了，把它滚到看得见（刚出现的控件排过版才知道在哪）。打字的只要光标看得见：
    /// 编辑器有整篇文章那么高，整个露出来就滚回开头了。
    pub(super) fn reveal_shown_focus(&mut self) {
        if !std::mem::take(&mut self.reveal_pending) {
            return;
        }
        if let Some(id) = self.shown_focus() {
            let margin = (REVEAL_MARGIN * self.scale).round() as i32;
            let bounds = self.tree.bounds(id);
            let area = self.tree.widget(id).text_cursor(bounds).unwrap_or(bounds);
            self.tree.reveal(id, area.inset(-margin));
        }
    }

    /// 排完版以后：控件要露出光标（[`crate::EventCx::reveal_caret`]）的，把光标连同四周一点滚到看得见。
    pub(super) fn reveal_caret(&mut self) {
        let Some(id) = self
            .caret_to_reveal
            .take()
            .filter(|id| self.tree.contains(*id))
        else {
            return;
        };
        if let Some(caret) = self.tree.widget(id).text_cursor(self.tree.bounds(id)) {
            let margin = (REVEAL_MARGIN * self.scale).round() as i32;
            self.tree.reveal(id, caret.inset(-margin));
        }
    }

    /// 排完版以后：控件自己要露出一块的（[`crate::Change::REVEAL`]），滚到看得见。
    pub(super) fn reveal_asked(&mut self) {
        for id in self.tree.take_reveal_requests() {
            if !self.tree.contains(id) {
                continue;
            }
            if let Some(area) = self.tree.widget(id).reveal_area(self.tree.bounds(id)) {
                let margin = (REVEAL_MARGIN * self.scale).round() as i32;
                self.tree.reveal(id, area.inset(-margin));
            }
        }
    }

    /// 显着焦点的控件（悬停底挪到它上面）。
    pub(super) fn shown_focus(&self) -> Option<NodeId> {
        self.focused.filter(|_| self.focus_shown)
    }

    /// 按了键：之后控件要的焦点显出来。
    pub(super) fn keys_drive(&mut self) {
        self.driver = Driver::Keys;
    }

    /// 指针按下了、挪到了别的控件上：焦点的样子藏起来，悬停底回去跟着指针。
    pub(super) fn pointer_drives(&mut self, common: &mut Common<A>, now: Instant) {
        self.driver = Driver::Pointer;
        self.show_focus(common, false, now);
    }

    /// Tab / Shift+Tab：按树的顺序换到下一个、上一个能拿焦点的控件，显出来。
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
        self.show_focus(common, true, now);
    }

    /// 按键沿着 `path`（根到拿着焦点的那个）往上交。显着焦点的控件上按空格、回车：先交给它（输入框打空格、
    /// 列表回车打开），它没用掉就当按了它一下（[`Event::Activate`]，和读屏软件按一下一样），还没用掉再往上交。
    /// 焦点没显着时不按：回车照旧往上交（对话框的确定）。
    pub(super) fn key_along(
        &mut self,
        common: &mut Common<A>,
        path: &[NodeId],
        input: &KeyInput,
        now: Instant,
    ) -> Status {
        let event = Event::Key(input.clone());
        let pressing = (input.key == Key::Enter || input.text.as_deref() == Some(" "))
            && !input.modifiers.ctrl
            && !input.modifiers.alt;
        match path.split_last() {
            Some((target, above)) if pressing && self.shown_focus() == Some(*target) => {
                if self.send(common, *target, &event, now) == Status::Handled
                    || self.send(common, *target, &Event::Activate(Pressed::Itself), now)
                        == Status::Handled
                {
                    return Status::Handled;
                }
                self.bubble(common, above, &event, now)
            }
            _ => self.bubble(common, path, &event, now),
        }
    }
}

#[cfg(test)]
impl<A: App> super::Runtime<A> {
    /// 窗口里显着焦点的控件在哪；焦点没显着是 `None`。
    pub(crate) fn shown_focus_bounds(&self, window: tondo::WindowId) -> Option<tondo::Rect> {
        let pane = self.pane(window);
        pane.shown_focus().map(|id| pane.tree.bounds(id))
    }
}
