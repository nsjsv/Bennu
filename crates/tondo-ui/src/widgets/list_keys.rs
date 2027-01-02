//! 拿着焦点的列表、网格的键盘：方向键挪焦点并只选它，Shift 从连选起点连过去，Ctrl 只挪焦点不改选中，
//! Ctrl+空格切换焦点那个，Ctrl+A 全选，Home/End、翻页，回车打开。网格里左右走一格、上下走一行；树里
//! 左右展开、收起（[`super::outline`]）；列表的左右、字母键不管，留给应用（上一级、打字跳转、vim
//! 字母层）。按着 Alt 的、带修饰键的回车也不管；应用的快捷键（[`List::shortcut_keys`]）先归应用。

use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

use tondo::{Key, KeyInput, Rect};

use super::course::Course;
use super::select::Settled;
use super::{CursorDue, List};
use crate::element::hash_key;
use crate::selection::Selection;
use crate::widget::{EventCx, Status};

pub(super) type FocusAction<S> = Rc<dyn Fn(&mut S, bool)>;
pub(super) type ShortcutKeys<S> = Rc<dyn Fn(&S, &KeyInput) -> bool>;

impl<S: 'static> List<S> {
    /// 列的是哪一批（第几次搜索的结果）：换了一批从头看起，不停在上一批滚到的地方。两批都有的照样滑到新位置。
    pub fn from_top(mut self, batch: impl Hash) -> Self {
        self.batch = Some(hash_key(&batch));
        self
    }

    /// 该不该有键盘焦点：文件视图是页面的主体，搜索框没占着时焦点就在它上面，方向键、翻页都归它
    /// （它知道自己多高，一页翻多少行它自己算）。
    pub fn focused(mut self, focused: bool) -> Self {
        self.wants_focus = Some(focused);
        self
    }

    /// 焦点不按描述来了、走了时做什么（点进了另一个窗格里的列表、Tab 走了进来）：应用照着改
    /// [`Self::focused`]，两边对得上。
    pub fn on_focus(mut self, action: impl Fn(&mut S, bool) + 'static) -> Self {
        self.on_focus = Some(Rc::new(action));
        self
    }

    /// 哪些键是应用的快捷键：列表不拿它挪焦点、打开，交回应用。用户能把 Ctrl+PageDown 这样的键绑给别的事，列表自己
    /// 不知道。
    pub fn shortcut_keys(mut self, bound: impl Fn(&S, &KeyInput) -> bool + 'static) -> Self {
        self.shortcut_keys = Some(Rc::new(bound));
        self
    }

    pub(super) fn focus_changed(&mut self, focused: bool, cx: &mut EventCx<'_, S>) {
        self.has_focus = focused;
        if let (Some(action), true) = (self.on_focus.clone(), self.wants_focus != Some(focused)) {
            cx.update(|app| action(app, focused));
        }
    }

    pub(super) fn key_pressed(&mut self, input: &KeyInput, cx: &mut EventCx<'_, S>) -> Status {
        let modifiers = input.modifiers;
        let bound = self.shortcut_keys.as_ref();
        if modifiers.alt || bound.is_some_and(|bound| bound(cx.app(), input)) {
            return Status::Ignored;
        }
        let control_letter = modifiers.ctrl.then_some(input.text.as_deref()).flatten();
        let current = &self.selection;
        let cursor = current.cursor();
        let plain = !modifiers.ctrl && !modifiers.shift;
        let next = match (input.key, control_letter) {
            (Key::Left | Key::Right, None)
                if plain && self.cell_width.is_none() && self.outline.is_some() =>
            {
                return self.fold_key(input.key, cx);
            }
            (_, Some("a")) => current.all(self.count),
            (Key::Other, Some(" ")) => match cursor {
                Some(cursor) => current.toggled(cursor),
                None => return Status::Ignored,
            },
            (Key::Enter, _) if !plain => return Status::Ignored,
            (Key::Enter, _) => {
                let (Some(cursor), Some(activate)) = (cursor, self.on_activate.clone()) else {
                    return Status::Ignored;
                };
                let item = self.item(cursor);
                cx.update(|app| activate(app, item));
                return Status::Handled;
            }
            (key, _) => {
                let Some(target) = self.step(key, cursor) else {
                    return Status::Ignored;
                };
                match (modifiers.ctrl, modifiers.shift) {
                    (_, true) => {
                        let span =
                            Selection::span(current.anchor().or(cursor).unwrap_or(target), target);
                        if modifiers.ctrl {
                            current.union(&span)
                        } else {
                            span
                        }
                    }
                    (true, false) => current.with_cursor(target),
                    (false, false) => Selection::only(target),
                }
            }
        };
        let stepped = plain && next.len() == 1 && next.cursor() != cursor;
        self.select(cx, next);
        if stepped {
            self.settle(cx, Settled::Stepped);
        }
        Status::Handled
    }

    /// 从 `cursor` 按 `key` 走到第几个；这个键不挪焦点（或者没有能选的）是 `None`。落到只给人看的项上
    /// 就接着往同一个方向走，那边没有了往回找（回到原处就是不动）。
    fn step(&self, key: Key, cursor: Option<usize>) -> Option<usize> {
        let target = self.heading(key, cursor)?;
        let forward = match cursor {
            Some(at) => target >= at,
            None => key != Key::End,
        };
        match forward {
            true => (self.choosable_after(target)).or_else(|| self.choosable_before(target)),
            false => (self.choosable_before(target)).or_else(|| self.choosable_after(target)),
        }
    }

    /// 从 `target` 起（算它自己）往后第一个能选的。只给人看的一段段跳过，正在传进来的可能有几万个。
    fn choosable_after(&self, target: usize) -> Option<usize> {
        let mut next = target;
        while let Some(inert) = self.inert_run(next) {
            next = inert.end;
        }
        (next < self.count).then_some(next)
    }

    /// 同 [`Self::choosable_after`]，往前找。
    fn choosable_before(&self, target: usize) -> Option<usize> {
        let mut next = target;
        while let Some(inert) = self.inert_run(next) {
            next = inert.start.checked_sub(1)?;
        }
        Some(next)
    }

    /// 从 `cursor` 按 `key` 对着第几个（不管能不能选）。还没有焦点时方向键落在第一个。上下、翻页按行走
    /// （[`super::lines`]：分组时跨组还在同一列）。
    fn heading(&self, key: Key, cursor: Option<usize>) -> Option<usize> {
        let last = self.count.checked_sub(1)?;
        let grid = self.cell_width.is_some();
        let turned = self.course.turn_key(key);
        let Some(at) = cursor else {
            return match turned {
                Key::Up | Key::Down | Key::Home | Key::PageUp | Key::PageDown => Some(0),
                Key::Left | Key::Right if grid => Some(0),
                Key::End => Some(last),
                _ => None,
            };
        };
        let lines = &self.lines;
        let target = match turned {
            Key::Up => lines.step_line(at, false).unwrap_or(at),
            Key::Down => lines.step_line(at, true).unwrap_or(at),
            Key::Left if grid => at.saturating_sub(1),
            Key::Right if grid => (at + 1).min(last),
            Key::Home => 0,
            Key::End => last,
            Key::PageUp | Key::PageDown => {
                // 翻一屏：落到一屏以外那一行的同一列。
                let (top, _, column) = lines.place(at);
                let page = self.scroller.viewport();
                let y = if key == Key::PageUp {
                    top - page
                } else {
                    top + page
                };
                lines.item_near(y, column, self.count).unwrap_or(at)
            }
            _ => return None,
        };
        Some(target)
    }
}

/// 键盘打开的右键菜单离选中项左边缘多远（逻辑像素），贴着它的下沿出来。
const MENU_INSET_X: f32 = 24.0;

impl<S: 'static> List<S> {
    /// 键盘打开的右键菜单弹在哪：选中的那一项下沿。
    pub(super) fn cursor_anchor(&self, bounds: Rect, scale: f32) -> Option<(f64, f64)> {
        let cursor = self
            .selection
            .cursor()
            .filter(|&cursor| cursor < self.count)?;
        let scale = f64::from(scale);
        let (top, _, column) = self.lines.place(cursor);
        let view = self.course.turn_rect(bounds);
        let (start, cell) = (self.start_beside() as f64, self.cell_pixels);
        let bottom = (top + f64::from(self.row_height)) * scale
            - self.scroller.pixel_offset() as f64
            + f64::from(self.pinned);
        // 选中的那一项滚到看不见了：菜单不跟着它弹到外面去。
        (bottom > f64::from(self.pinned) && bottom <= f64::from(view.height)).then(|| {
            // 左边、下沿，按窗口里的看。
            let row = f64::from(self.row_height) * scale;
            let (left, _) = self
                .course
                .turn((start + column as f64 * cell, bottom - row));
            let (_, bottom) = self
                .course
                .turn((start + (column + 1) as f64 * cell, bottom));
            (
                f64::from(bounds.x) + left + f64::from(MENU_INSET_X) * scale,
                f64::from(bounds.y) + bottom,
            )
        })
    }

    /// 底下这么高（逻辑像素）正被浮着的东西盖着：往下排的，光标挪到哪一项都露在它上面。只管之后挪的，盖上来的时候不动。
    pub fn covered_below(mut self, covered: f32) -> Self {
        self.covered_below = covered;
        self
    }

    /// 光标那一项（按排的方向，[`super::course`]）要露着的那一段。
    fn cursor_span(&self, viewport: f64) -> Option<Range<f64>> {
        let cursor = self.selection.cursor();
        let (top, ..) = self
            .lines
            .place(cursor.filter(|&cursor| cursor < self.count)?);
        let row = top..top + f64::from(self.row_height);
        let free = viewport - f64::from(self.row_height);
        let covered = f64::from(self.covered_below).min(free.max(0.0));
        Some(self.course.shows(row, viewport, covered))
    }

    /// 胶片条上光标那一项就在（或者正滑去）它该在的正中。
    pub(super) fn centred_on_cursor(&self) -> bool {
        let span = self.cursor_span(self.scroller.viewport());
        let centred = |span: Range<f64>| {
            let wanted = self.scroller.revealing(span.start, span.end);
            (wanted - self.scroller.heading()).abs() < 0.5
        };
        self.course == Course::Film && span.is_some_and(centred)
    }

    /// 光标那一项该露出来又滚在外面就滚过去；`viewport` 是看得见的高度。返回是不是要滑过去。
    pub(super) fn show_due_cursor(&mut self, viewport: f64) -> bool {
        if self.count == 0 {
            return false;
        }
        let due = std::mem::replace(&mut self.cursor_due, CursorDue::Shown);
        let Some(shown) = self.cursor_span(viewport) else {
            return false;
        };
        match due {
            CursorDue::Shown => false,
            CursorDue::Arriving => {
                self.scroller.show(shown.start, shown.end, viewport);
                false
            }
            CursorDue::Moved => {
                self.scroller.reveal(shown.start, shown.end);
                true
            }
        }
    }
}
