//! 子菜单：键盘、点开哪一行的；指针正往开着的子菜单走（斜着划过别的行）时先不换，停下来才换。

use tondo::{PopupSide, Rect};

use super::{keyed_menu_panel, MenuPanel, PADDING, SWITCH_DELAY};
use crate::element::Element;
use crate::widget::{Anchor, Change, EventCx};

impl<S: 'static> MenuPanel<S> {
    pub(super) fn submenu_of(&self, index: usize, keyboard: bool) -> Element<S> {
        let item = &self.items[index];
        let height = Self::row_height(item);
        let scrolled = self.shift as f32 / self.scroller.scale();
        let top = PADDING + self.row_top(index) - scrolled;
        let anchor = Anchor {
            area: Some((0.0, top, self.width, height)),
            side: PopupSide::Beside,
        };
        // 按行认：换了一行就是新的一块菜单（新的面、重新淡入），不是把原来那块改成另一行的。
        keyed_menu_panel(item.submenu.clone(), anchor, keyboard, self.keys.clone()).key(index)
    }

    /// 指针移到 `to`，下面是 `target`（有子菜单的那一行，或者 `None`）：和开着的一样就不动；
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
        self.pending = Some(target);
        cx.wake_after(SWITCH_DELAY);
    }

    /// 指针从上次的位置移到 `to`，是在往开着的子菜单走：`to` 落在上次的位置和子菜单近边两个角
    /// 围成的三角形里。子菜单 `area` 在右边就看它的左边，被翻到左边了就看它的右边。
    fn heading_to_submenu(&self, to: (f64, f64), area: Option<Rect>, bounds: Rect) -> bool {
        let (Some(from), Some(area)) = (self.pointer, area) else {
            return false;
        };
        let edge = if area.x >= bounds.x + bounds.width / 2 {
            area.x
        } else {
            area.right()
        };
        let corner = |y: i32| (f64::from(edge), f64::from(y));
        in_triangle(to, from, corner(area.y), corner(area.bottom()))
    }

    pub(super) fn open_submenu(
        &mut self,
        index: Option<usize>,
        keyboard: bool,
        cx: &mut EventCx<'_, S>,
    ) {
        self.pending = None;
        let index = index.filter(|index| !self.items[*index].submenu.is_empty());
        if self.open != index {
            self.open = index;
            self.keyboard = keyboard;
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
