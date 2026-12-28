//! 菜单里排着好几格的一行（圆点、横按钮）：指着哪一格、键盘左右走、高光和读屏软件认的编号。横着走出去再上下换行，
//! 尽量还指着原来那一格。

use std::rc::Rc;

use tondo::accesskit::Node;
use tondo::Rect;

use super::super::menu_item::MenuItem;
use super::button_row::buttons_per_line;
use super::{dots, MenuPanel};
use crate::glow::Spot;
use crate::widget::EventCx;

impl<S: 'static> MenuPanel<S> {
    /// 第 `row` 行的头一格在高光、读屏软件那里的编号：各行自己的编号后面接着往下编。
    fn first_part(&self, row: usize) -> usize {
        let before = self.items[..row].iter().map(MenuItem::cells);
        self.items.len() + before.sum::<usize>()
    }

    /// 编号 `part` 是哪一行的第几格；不是格子的没有。
    pub(super) fn cell_of_part(&self, part: usize) -> Option<(usize, usize)> {
        let mut first = self.items.len();
        self.items.iter().enumerate().find_map(|(row, item)| {
            let cells = first..first + item.cells();
            first = cells.end;
            cells.contains(&part).then(|| (row, part - cells.start))
        })
    }

    /// 第 `row` 行的第 `cell` 格在菜单里的范围。
    pub(super) fn cell(&self, row: usize, cell: usize, width: i32, scale: f32) -> Rect {
        let of_row = self.row(row, width, scale);
        let item = &self.items[row];
        match item.dots.is_empty() {
            true => Self::button_cell(of_row, cell, item, scale),
            false => Self::dot_cell(of_row, cell, scale),
        }
    }

    /// 编号 `part` 的那一格高光画在哪。
    pub(super) fn cell_spot(&self, part: usize, scale: f32) -> Option<Spot> {
        let (row, cell) = self.cell_of_part(part)?;
        let rect = self.cell(row, cell, self.size.0, scale);
        let radius = match self.items[row].dots.is_empty() {
            true => self.row_radius,
            false => rect.width as f32 / 2.0,
        };
        Some(Spot {
            rect,
            radius,
            ring: None,
        })
    }

    /// 高亮在第 `index` 行时高光、读屏软件认的编号：有格子的是指着的那一格。
    pub(super) fn part_of(&self, index: usize) -> usize {
        match self.items[index].cells() {
            0 => index,
            _ => self.first_part(index) + self.pointed,
        }
    }

    /// 编号 `part` 是第几行；是一格的先指着它。
    pub(super) fn row_of_part(&mut self, part: usize) -> usize {
        match self.cell_of_part(part) {
            Some((row, cell)) => {
                self.pointed = cell;
                row
            }
            None => part,
        }
    }

    /// 菜单上 `local`（物理像素，相对菜单左上角）那里能点的那一行、那一格的编号；有格子的行上要正指着其中一格。
    pub(super) fn part_under(&self, local: (f64, f64), scale: f32) -> Option<usize> {
        let row = self.row_under(local, scale)?;
        if !self.items[row].enabled() {
            return None;
        }
        match self.items[row].cells() {
            0 => Some(row),
            cells => {
                let under = (0..cells).find(|cell| {
                    let cell = self.cell(row, *cell, self.size.0, scale);
                    cell.contains(local.0, local.1)
                })?;
                Some(self.first_part(row) + under)
            }
        }
    }

    /// 高亮换到编号 `part` 的那一行、那一格。
    pub(super) fn highlight_part(&mut self, part: Option<usize>, cx: &mut EventCx<'_, S>) {
        let pointed = self.pointed;
        let row = part.map(|part| self.row_of_part(part));
        match row == self.active && pointed != self.pointed {
            true => self.highlighted(cx),
            false => self.highlight(row, cx),
        }
    }

    /// 高亮在有格子的一行上时，左右走一格；走不动（到头了、不在那种行上）返回假。
    pub(super) fn step_cell(&mut self, forward: bool, cx: &mut EventCx<'_, S>) -> bool {
        let cells = self.active.map_or(0, |row| self.items[row].cells());
        let next = match forward {
            true => self.pointed + 1,
            false => self.pointed.wrapping_sub(1),
        };
        if next >= cells {
            return false;
        }
        self.pointed = next;
        self.highlighted(cx);
        true
    }

    /// 格子折成好几行时，上下先在它们中间走；走出去了（到头那一行、不在那种行上）返回假。
    pub(super) fn step_line(&mut self, down: bool, cx: &mut EventCx<'_, S>) -> bool {
        let Some(item) = self.active.map(|row| &self.items[row]) else {
            return false;
        };
        let per_line = match (item.dots.is_empty(), item.buttons.is_empty()) {
            (true, true) => return false,
            (false, _) => dots::PER_LINE,
            (true, false) => buttons_per_line(item),
        };
        let last = item.cells() - 1;
        let line = self.pointed / per_line;
        self.pointed = match down {
            true if line < last / per_line => (self.pointed + per_line).min(last),
            false if line > 0 => self.pointed - per_line,
            true | false => return false,
        };
        self.highlighted(cx);
        true
    }

    /// 点了第 `row` 行指着的那一格：圆点勾上、去掉，菜单留着；横按钮做完就收起所有菜单。
    pub(super) fn press_cell(&self, row: usize, cx: &mut EventCx<'_, S>) {
        let item = &self.items[row];
        if let Some(dot) = item.dots.get(self.pointed) {
            let action = Rc::clone(&dot.action);
            return cx.update(|app| action(app));
        }
        let action = Rc::clone(&item.buttons[self.pointed].action);
        cx.update(|app| action(app));
        cx.close_menus();
    }

    /// 每一格一块，按编号的先后。
    pub(super) fn cell_nodes(&self, bounds: Rect, scale: f32) -> Vec<Node> {
        let rows = self.items.iter().enumerate();
        rows.flat_map(|(row, item)| {
            (0..item.cells()).map(move |cell| {
                let area = self.cell(row, cell, bounds.width, scale);
                let area = area.translate(bounds.x, bounds.y);
                match item.dots.get(cell) {
                    Some(dot) => Self::dot_node(dot, area),
                    None => {
                        let open = self.open == Some(self.first_part(row) + cell);
                        Self::button_node(&item.buttons[cell], area, open)
                    }
                }
            })
        })
        .collect()
    }
}
