//! 子菜单：哪一行、哪一格横按钮的开着。一行的停上去、点开，弹在旁边；一格横按钮的按右键（键盘是菜单键、Shift+F10）才开，
//! 弹在它下面。指针正往开着的子菜单走（斜着划过别的行）时先不换，停下来才换。

use std::time::Instant;

use tondo::{Key, KeyInput, PopupSide, Rect};

use super::{keyed_menu_panel, MenuItem, MenuPanel, PADDING, SWITCH_DELAY};
use crate::element::Element;
use crate::widget::{Anchor, Change, EventCx};

/// 停一下再换的子菜单。
pub(super) struct Pending {
    pub(super) due: Instant,
    /// 换成哪一个的；`None` 是收起。
    target: Option<usize>,
}

/// 按的是不是「开右键菜单」的键。
pub(super) fn asks_for_menu(input: &KeyInput) -> bool {
    match input.key {
        Key::Menu => true,
        Key::Function(10) => input.modifiers.shift,
        _ => false,
    }
}

impl<S: 'static> MenuPanel<S> {
    /// 编号 `part` 的那一行、那一格的子菜单；没有的是空的。
    fn submenu_items(&self, part: usize) -> &[MenuItem<S>] {
        if let Some(item) = self.items.get(part) {
            return &item.submenu;
        }
        self.cell_of_part(part)
            .and_then(|(row, cell)| self.items[row].buttons.get(cell))
            .map_or(&[], |button| &button.submenu)
    }

    pub(super) fn has_submenu(&self, part: usize) -> bool {
        !self.submenu_items(part).is_empty()
    }

    pub(super) fn submenu_of(&self, part: usize, keyboard: bool) -> Element<S> {
        let scale = self.scroller.scale();
        let anchor = match self.cell_of_part(part) {
            Some((row, cell)) => {
                let area = self.cell(row, cell, self.size.0, scale);
                let logical = |physical: i32| physical as f32 / scale;
                Anchor {
                    area: Some((
                        logical(area.x),
                        logical(area.y),
                        logical(area.width),
                        logical(area.height),
                    )),
                    side: PopupSide::Below,
                }
            }
            None => {
                let top = PADDING + self.row_top(part) - self.shift as f32 / scale;
                let height = Self::row_height(&self.items[part]);
                Anchor {
                    area: Some((0.0, top, self.width, height)),
                    side: PopupSide::Beside,
                }
            }
        };
        // 按行、按格认：换了一个就是新的一块菜单（新的面、重新淡入），不是把原来那块改成另一个的。
        let items = self.submenu_items(part).to_vec();
        keyed_menu_panel(items, anchor, keyboard, self.keys.clone()).key(part)
    }

    /// 指针移到 `to`，下面是 `target`（停上去就开子菜单的那一行、已经开着的那一格，或者 `None`）：和开着的一样就不动；
    /// 正往开着的子菜单走就先不换，指针停下来才换；别的情况马上换。
    pub(super) fn aim(&mut self, to: (f64, f64), target: Option<usize>, cx: &mut EventCx<'_, S>) {
        let heading = self.heading_to_submenu(to, cx.popup_area(), cx.bounds());
        self.pointer = Some(to);
        if target == self.open {
            self.pending = None;
        } else if heading {
            // 每动一下都重新等：一直在往那边走就一直不换。
            self.defer(target, cx);
        } else {
            self.open_submenu(target, false, cx);
        }
    }

    /// 停一下再换成 `target`：到点前指针回来了就作罢。
    pub(super) fn defer(&mut self, target: Option<usize>, cx: &mut EventCx<'_, S>) {
        let due = cx.now() + SWITCH_DELAY;
        self.pending = Some(Pending { due, target });
        self.set_alarm(cx);
    }

    /// 停够了就换。
    pub(super) fn switch_if_due(&mut self, cx: &mut EventCx<'_, S>) {
        let now = cx.now();
        let Some(due) = self.pending.take_if(|pending| pending.due <= now) else {
            return;
        };
        self.open_submenu(due.target, false, cx);
        if !self.hovered {
            self.highlight(None, cx);
        }
    }

    /// 指针从上次的位置移到 `to`，是在往开着的子菜单走：`to` 落在上次的位置和子菜单近边两个角
    /// 围成的三角形里。一行的子菜单 `area` 在右边就看它的左边，被翻到左边了就看它的右边；一格横按钮的在下面看它的
    /// 上边，翻上去了看它的下边。
    fn heading_to_submenu(&self, to: (f64, f64), area: Option<Rect>, bounds: Rect) -> bool {
        let (Some(from), Some(area)) = (self.pointer, area) else {
            return false;
        };
        let corner = |x: i32, y: i32| (f64::from(x), f64::from(y));
        let (one, other) = match self.open.is_some_and(|part| part >= self.items.len()) {
            true => {
                let edge = match f64::from(area.y) >= from.1 {
                    true => area.y,
                    false => area.bottom(),
                };
                (corner(area.x, edge), corner(area.right(), edge))
            }
            false => {
                let edge = match area.x >= bounds.x + bounds.width / 2 {
                    true => area.x,
                    false => area.right(),
                };
                (corner(edge, area.y), corner(edge, area.bottom()))
            }
        };
        in_triangle(to, from, one, other)
    }

    pub(super) fn open_submenu(
        &mut self,
        part: Option<usize>,
        keyboard: bool,
        cx: &mut EventCx<'_, S>,
    ) {
        self.pending = None;
        let part = part.filter(|part| self.has_submenu(*part));
        if self.open != part {
            self.open = part;
            self.keyboard = keyboard;
            self.tip.leave();
            cx.invalidate(Change::LAYOUT);
        }
    }
}

/// `point` 在三角形 `a b c` 里（边上也算）。
fn in_triangle(point: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> bool {
    let side = |from: (f64, f64), to: (f64, f64)| {
        (to.0 - from.0) * (point.1 - from.1) - (to.1 - from.1) * (point.0 - from.0)
    };
    let sides = [side(a, b), side(b, c), side(c, a)];
    !(sides.iter().any(|side| *side < 0.0) && sides.iter().any(|side| *side > 0.0))
}
