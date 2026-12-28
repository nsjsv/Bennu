//! 菜单里的一行行：多高、在哪、鼠标和键盘停到哪一行。

use tondo::{Key, KeyInput, Rect};

use crate::glow::{Glow, Parking, Spot};
use crate::widget::{Change, EventCx};
use crate::widgets::menu_item::{Action, MenuItem};
use crate::widgets::scroller::GUTTER;

use super::button_row::buttons_height;
use super::dots::dots_height;
use super::{MenuPanel, ITEM_HEIGHT, OPENER, PADDING, SEPARATOR_HEIGHT};

impl<S: 'static> MenuPanel<S> {
    pub(super) fn row_height(item: &MenuItem<S>) -> f32 {
        match (item.separator, item.dots.len(), item.buttons.len()) {
            (true, _, _) => SEPARATOR_HEIGHT,
            (false, 0, 0) => ITEM_HEIGHT,
            (false, 0, _) => buttons_height(item),
            (false, dots, _) => dots_height(dots),
        }
    }

    /// 第 `index` 行在所有行里从多高开始（逻辑像素，不算上面的内边距、不算滚）。
    pub(super) fn row_top(&self, index: usize) -> f32 {
        self.items[..index].iter().map(Self::row_height).sum()
    }

    /// 第 `index` 行在菜单里的范围（物理像素，相对菜单左上角，滚过的算上）。有滚动条时行让出它那一条。
    pub(super) fn row(&self, index: usize, width: i32, scale: f32) -> Rect {
        let px = |logical: f32| (logical * scale).round() as i32;
        let top = PADDING + self.row_top(index);
        let padding = px(PADDING);
        let right = if self.scrolls { px(GUTTER) } else { padding };
        Rect::new(
            padding,
            px(top) - self.shift,
            width - padding - right,
            px(top + Self::row_height(&self.items[index])) - px(top),
        )
    }

    /// 上下内边距之间、露出行的那一块（物理像素，相对菜单左上角）。
    pub(super) fn viewport(&self, scale: f32) -> Rect {
        let padding = (PADDING * scale).round() as i32;
        Rect::from_edges(0, padding, self.size.0, self.size.1 - padding)
    }

    /// 菜单上 `local`（物理像素，相对菜单左上角）那里是哪一行：滚出去、被内边距盖住的行点不到。
    pub(super) fn row_under(&self, (x, y): (f64, f64), scale: f32) -> Option<usize> {
        if !self.viewport(scale).contains(x, y) {
            return None;
        }
        (0..self.items.len()).find(|index| self.row(*index, self.size.0, scale).contains(x, y))
    }

    /// 键盘选到的那一行滑到看得见。
    pub(super) fn reveal(&mut self, index: Option<usize>) {
        if let Some(index) = index {
            let top = f64::from(self.row_top(index));
            let height = f64::from(Self::row_height(&self.items[index]));
            self.scroller.reveal(top, top + height);
        }
    }

    /// 下一行、上一行能点的（转圈）。
    pub(super) fn step(&self, forward: bool) -> Option<usize> {
        let count = self.items.len();
        // 没有高亮的时候，往下从头一行起，往上从最后一行起。
        (0..count)
            .map(|passed| match forward {
                true => (self.active.map_or(0, |active| active + 1) + passed) % count,
                false => (self.active.unwrap_or(0) + count - 1 - passed) % count,
            })
            .find(|index| self.items[*index].enabled())
    }

    /// 点了第 `index` 行：做它的事（要勾上、去掉的菜单留着，别的收起所有菜单）；没有自己的事的打开子菜单。
    pub(super) fn press(&mut self, index: usize, cx: &mut EventCx<'_, S>) {
        if self.items[index].cells() > 0 {
            return self.press_cell(index, cx);
        }
        match self.items[index].action.clone() {
            Some(Action::App(action)) => {
                cx.update(|app| action(app));
                cx.close_menus();
            }
            Some(Action::Toggle(action)) => cx.update(|app| action(app)),
            Some(Action::Owner(command)) => {
                cx.command_owner(command);
                cx.close_menus();
            }
            None => self.open_submenu(Some(index), false, cx),
        }
    }

    /// 在第 `index` 行上按了回车：有子菜单就进去，没有就和点它一样。
    pub(super) fn enter(&mut self, index: usize, cx: &mut EventCx<'_, S>) {
        match self.items[index].submenu.is_empty() {
            true => self.press(index, cx),
            false => self.open_submenu(Some(index), true, cx),
        }
    }

    /// 这一下是哪个键：应用另外定了的照它的。
    pub(super) fn key_meant(&self, input: &KeyInput, cx: &EventCx<'_, S>) -> Key {
        self.keys
            .as_ref()
            .and_then(|keys| keys(cx.app(), input))
            .unwrap_or(input.key)
    }

    /// 按键打出了字（没按着 Ctrl、Alt）：交给直接打字找，找到就高亮、滚到看得见。返回是不是当成了打字。
    pub(super) fn typed_search(&mut self, input: &KeyInput, cx: &mut EventCx<'_, S>) -> bool {
        let Some(text) = input.text.as_deref() else {
            return false;
        };
        let modified = input.modifiers.ctrl || input.modifiers.alt;
        let control = text.chars().any(char::is_control);
        let starts_with_space = text == " " && !self.type_ahead.typing(cx.now());
        if modified || control || starts_with_space {
            return false;
        }
        let labels: Vec<Option<&str>> = self
            .items
            .iter()
            .map(|item| (item.enabled() && item.cells() == 0).then_some(item.label.as_str()))
            .collect();
        let found = self.type_ahead.find(text, cx.now(), self.active, &labels);
        if found.is_some() {
            self.highlight(found, cx);
            self.reveal(found);
        }
        true
    }

    pub(super) fn highlight(&mut self, index: Option<usize>, cx: &mut EventCx<'_, S>) {
        if self.active != index {
            self.active = index;
            // 上下换行时还指着原来那一格；这一行没那么多格就指最后一格。
            let cells = index.map_or(0, |row| self.items[row].cells());
            if cells > 0 {
                self.pointed = self.pointed.min(cells - 1);
            }
            self.highlighted(cx);
        }
    }

    /// 高亮换了地方（换了一行、一行里换了一格）。
    pub(super) fn highlighted(&mut self, cx: &mut EventCx<'_, S>) {
        self.name_dot();
        self.aim_glow(cx.scale());
        self.aim_tip(cx);
        cx.invalidate(Change::PAINT | Change::ACCESS);
    }

    /// 告诉高亮现在指着哪一行（指针下面的、键盘选到的）、开菜单的控件和各行在哪（菜单左上角起的物理像素，
    /// 滚过的算上）。合成器摆好菜单以前不知道开它的控件在哪，先不动。
    pub(super) fn aim_glow(&mut self, scale: f32) {
        if !self.placed {
            return;
        }
        let (width, radius, visible) = (self.size.0, self.row_radius, self.viewport(scale));
        let mut glow = std::mem::replace(&mut self.glow, Glow::new());
        let place = |index: usize| {
            if index == OPENER {
                return self.opener.map(|spot| (spot, visible));
            }
            if index >= self.items.len() {
                return self.cell_spot(index, scale).map(|spot| (spot, visible));
            }
            self.items[index].enabled().then(|| {
                let spot = Spot {
                    rect: self.row(index, width, scale),
                    radius,
                    ring: None,
                };
                (spot, visible)
            })
        };
        let pointed = self
            .active
            .map(|index| (self.part_of(index), Parking::Elsewhere));
        let opener = self.opener.map(|_| OPENER);
        glow.aim(pointed, opener, &place, visible, scale);
        self.glow = glow;
    }
}
