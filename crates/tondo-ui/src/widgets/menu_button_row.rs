//! 菜单最上面的横按钮（剪切、复制……）：写名字的几个平分一行，图标在上、名字在下；不写名字的只有图标，挨着排在左边。
//! 一行放不下的折到下一行。
//! 点一个做完就收起菜单。

use tondo::accesskit::{self, Node, Role};
use tondo::{Painter, Rect, TextLine};

use super::super::icon::{draw_icon, Icon};
use super::super::menu_item::{MenuItem, RowButton};
use super::{MenuPanel, RowText, ICON, ITEM_HEIGHT, TEXT_INSET};
use crate::widget::{access_rect, PaintCx};
use crate::widgets::pull_grid::CellGrid;

/// 只有图标时一格是这么大的方块，和别的行一样高（逻辑像素）。
const CELL: f32 = ITEM_HEIGHT;
/// 只有图标、写着名字时一行最多几格。
const PER_LINE: usize = 8;
const NAMED_PER_LINE: usize = 4;
/// 写着名字时一格多高，名字那一行多高、离底多远；图标离顶多远，不写名字时正好在正中（逻辑像素）。
const NAMED_HEIGHT: f32 = 54.0;
const ICON_TOP: f32 = (CELL - ICON) / 2.0;
const NAME_HEIGHT: f32 = 18.0;
const NAME_BOTTOM: f32 = 6.0;
/// 右键能展开的，图标右下角的小箭头多大（逻辑像素）。
const MARK: f32 = 8.0;
/// 写着名字时一格最窄多宽；名字两边各留多少，再长的名字写到多宽就省略（逻辑像素）。
const LEAST_WIDTH: f32 = 40.0;
const NAME_INSET: f32 = 6.0;
const LONGEST_NAME: f32 = 76.0;

/// `count` 个横按钮在 `width`（逻辑像素）宽的一行里怎么排：写名字的平分这一行。别处照着菜单的样子画时也用它。
pub fn menu_button_grid(named: bool, count: usize, width: f32) -> CellGrid {
    if !named {
        return CellGrid {
            columns: PER_LINE,
            width: CELL,
            height: CELL,
        };
    }
    let columns = count.clamp(1, NAMED_PER_LINE);
    CellGrid {
        columns,
        width: width / columns as f32,
        height: NAMED_HEIGHT,
    }
}

/// `item` 的横按钮怎么排，除了写着名字时一格多宽。
fn grid<S: 'static>(item: &MenuItem<S>) -> CellGrid {
    menu_button_grid(item.named, item.buttons.len(), 0.0)
}

/// 这些横按钮一共多高（逻辑像素）。
pub(super) fn buttons_height<S: 'static>(item: &MenuItem<S>) -> f32 {
    let grid = grid(item);
    grid.lines(item.buttons.len()) as f32 * grid.height
}

/// 一行几格。
pub(super) fn buttons_per_line<S: 'static>(item: &MenuItem<S>) -> usize {
    grid(item).columns
}

/// 只有图标时头一格离行的左边多远：图标和别的行的图标竖着对齐。
fn first_cell() -> f32 {
    TEXT_INSET + (ICON - CELL) / 2.0
}

/// 一行要多宽（物理像素）：写着名字的各格一样宽，照最长的名字。
pub(super) fn buttons_width<S: 'static>(item: &MenuItem<S>, line: &RowText, scale: f32) -> f32 {
    let count = grid(item).columns.min(item.buttons.len()) as f32;
    if !item.named {
        return (2.0 * first_cell() + count * CELL) * scale;
    }
    let widths = line.cell_names.iter().map(|name| name.width());
    let widest = widths.fold(0.0, f32::max).min(LONGEST_NAME * scale);
    let name = widest + 2.0 * NAME_INSET * scale;
    count * name.max(LEAST_WIDTH * scale).ceil()
}

/// `width` 宽的一格里名字能写多宽（物理像素）。
fn name_room(width: i32, scale: f32) -> i32 {
    width - 2 * (NAME_INSET * scale).round() as i32
}

impl<S: 'static> MenuPanel<S> {
    /// 横按钮在 `row` 上时第 `cell` 格的范围：格和格之间没有缝，平分时除不尽的零头摊开。
    pub(super) fn button_cell(row: Rect, cell: usize, item: &MenuItem<S>, scale: f32) -> Rect {
        let grid = grid(item);
        let edge = |column: usize| match item.named {
            true => row.x + (row.width as usize * column / grid.columns) as i32,
            false => row.x + ((first_cell() + column as f32 * CELL) * scale).round() as i32,
        };
        let top = |line: usize| row.y + (line as f32 * grid.height * scale).round() as i32;
        let (line, column) = (cell / grid.columns, cell % grid.columns);
        Rect::from_edges(edge(column), top(line), edge(column + 1), top(line + 1))
    }

    /// `name` 在 `width`（物理像素）宽的一格里写得下。
    pub(super) fn name_fits(name: &TextLine, width: i32, scale: f32) -> bool {
        name.width().ceil() as i32 <= name_room(width, scale)
    }

    /// `open` 是它的子菜单开着没有。
    pub(super) fn button_node(button: &RowButton<S>, area: Rect, open: bool) -> Node {
        let mut node = Node::new(Role::MenuItem);
        node.set_label(button.name.as_str());
        node.add_action(accesskit::Action::Click);
        node.set_bounds(access_rect(area));
        if !button.submenu.is_empty() {
            node.set_expanded(open);
        }
        node
    }

    /// 画横按钮那一排，`row` 是它在面上的范围。
    pub(super) fn paint_buttons(
        &self,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        (item, line): (&MenuItem<S>, &RowText),
        row: Rect,
        alpha: f32,
    ) {
        let palette = &cx.theme.palette;
        let px = |logical: f32| (logical * cx.scale).round() as i32;
        let size = px(ICON);
        for (index, (button, name)) in item.buttons.iter().zip(&line.cell_names).enumerate() {
            let cell = Self::button_cell(row, index, item, cx.scale);
            let left = cell.x + (cell.width - size) / 2;
            let frame = Rect::new(left, cell.y + px(ICON_TOP), size, size);
            draw_icon(painter, &button.icon, frame, palette.text.with_alpha(alpha));
            if !button.submenu.is_empty() {
                let mark = px(MARK);
                let mark = Rect::new(frame.right(), frame.bottom() - mark, mark, mark);
                let color = palette.muted.with_alpha(palette.muted.a * alpha);
                draw_icon(painter, &Icon::ChevronDown, mark, color);
            }
            if !item.named {
                continue;
            }
            let room = name_room(cell.width, cx.scale);
            let width = (name.width().ceil() as i32).min(room);
            let middle = (cx.px(NAME_HEIGHT) - name.height()) / 2.0;
            let y = cell.bottom() - px(NAME_BOTTOM) - px(NAME_HEIGHT) + middle.round() as i32;
            let x = cell.x + (cell.width - width) / 2;
            let color = palette.muted.with_alpha(palette.muted.a * alpha);
            name.draw_fitted(painter, cx.text, x, y, room, color);
        }
    }
}
