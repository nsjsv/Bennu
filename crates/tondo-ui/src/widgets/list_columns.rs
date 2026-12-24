//! 详细列表的列：标题、宽、靠哪边，以及按列宽摆一行里的各格。表头和每一行按同一个规矩分宽
//! （[`widths`]），上下对得齐。

use std::rc::Rc;

use crate::element::Element;
use crate::units::{Align, Constraints, Extent, Frame};
use crate::widget::{newer, Change, Children, LayoutCx, Widget};

/// 一格里的内容离列的两边多远（逻辑像素）：挨着的两列中间空出两倍这么多。
pub(crate) const CELL_PADDING: f32 = 8.0;
/// 拖窄一列最窄到多少（逻辑像素）。
pub(crate) const MIN_COLUMN_WIDTH: f32 = 48.0;

/// 详细列表的一列。
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub(crate) title: String,
    /// 设定的宽（逻辑像素）。
    pub(crate) width: f32,
    pub(crate) align: Align,
    pub(crate) grow: bool,
    pub(crate) branches: bool,
}

impl Column {
    /// 标题是 `title`、`width` 逻辑像素宽的一列。列表比各列加起来窄时每列照这个宽排、横着滚，
    /// 不挤：挤窄了名字只剩几个字、时间只剩半截，什么都看不清。
    pub fn new(title: impl Into<String>, width: f32) -> Self {
        Self {
            title: title.into(),
            width,
            align: Align::Start,
            grow: false,
            branches: false,
        }
    }

    /// 这一列的内容和标题靠哪边：大小这种数字靠右，位数对得齐。
    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    /// 列表比各列加起来宽时，多出来的给这一列（好几列都要时按设定的宽分）。给名字列：只有它的
    /// 内容长短不一，别的列拉宽了只是字中间空得很开。
    pub fn grow(mut self) -> Self {
        self.grow = true;
        self
    }

    /// 能展开的列表（[`super::List::outline`]）里缩进和小箭头在这一列，换到第几列都跟着它。哪一列都没说时在第一列。
    pub fn branches(mut self) -> Self {
        self.branches = true;
        self
    }
}

/// 缩进和小箭头在第几列。
pub(crate) fn branching(columns: &[Column]) -> usize {
    columns
        .iter()
        .position(|column| column.branches)
        .unwrap_or(0)
}

/// 按哪一列排的序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortOrder {
    Ascending,
    Descending,
}

/// 各列设定的宽加起来（物理像素）：比看得见的宽就横着滚。
pub(crate) fn natural_width(columns: &[Column], scale: f32) -> i32 {
    columns
        .iter()
        .map(|column| pixels(column.width, scale))
        .sum()
}

/// 各列在 `room` 那么宽（物理像素）里各占多宽（物理像素，整数，表头和各行算出来一样）：先按
/// 设定的宽，多出来的按设定的宽分给要的列，除不尽的零头给最后一个要的。
pub(crate) fn widths(columns: &[Column], room: i32, scale: f32) -> Vec<i32> {
    let mut widths: Vec<i32> = columns
        .iter()
        .map(|column| pixels(column.width, scale))
        .collect();
    let extra = room - widths.iter().sum::<i32>();
    let growing: i32 = columns
        .iter()
        .zip(&widths)
        .filter(|(column, _)| column.grow)
        .map(|(_, width)| *width)
        .sum();
    if extra <= 0 || growing <= 0 {
        return widths;
    }
    let mut left = extra;
    let mut last = None;
    for (index, column) in columns.iter().enumerate() {
        if column.grow {
            let share = (i64::from(extra) * i64::from(widths[index]) / i64::from(growing)) as i32;
            widths[index] += share;
            left -= share;
            last = Some(index);
        }
    }
    if let Some(last) = last {
        widths[last] += left;
    }
    widths
}

fn pixels(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

/// 详细列表的一行：各格按列宽排，每格的内容按自己的大小放（放不下的字末尾省略），按列的
/// 靠边放，上下居中。
pub(crate) struct DetailRow<S: 'static> {
    columns: Rc<[Column]>,
    /// 新描述带来的各格，交给树以后就空了。
    cells: Option<Vec<Element<S>>>,
}

pub(crate) fn detail_row<S: 'static>(columns: Rc<[Column]>, cells: Vec<Element<S>>) -> Element<S> {
    Element::new(DetailRow {
        columns,
        cells: Some(cells),
    })
}

impl<S: 'static> Widget<S> for DetailRow<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: DetailRow<S> = newer(newer_widget);
        let change = Change::layout_if(&self.columns, &incoming.columns);
        self.columns = incoming.columns;
        self.cells = incoming.cells;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(self.cells.take().expect("每份新描述都带着各格"))
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let size = constraints.max;
        let padding = (CELL_PADDING * scale).round();
        let widths = widths(&self.columns, size.width.round() as i32, scale);
        let mut x = 0.0;
        for ((child, column), width) in cx.children().into_iter().zip(&*self.columns).zip(widths) {
            let room = (width as f32 - 2.0 * padding).max(0.0);
            let content = cx.measure(child, Constraints::new(room, size.height));
            cx.place(
                child,
                x + padding + column.align.offset(room, content.width).round(),
                ((size.height - content.height) / 2.0).max(0.0).round(),
            );
            x += width as f32;
        }
        size
    }
}

crate::into_element!(generic DetailRow);

#[cfg(test)]
mod tests {
    use super::{widths, Column};

    #[test]
    fn extra_room_goes_to_growing_columns_and_narrow_rooms_keep_set_widths() {
        let columns = [
            Column::new("名称", 200.0).grow(),
            Column::new("大小", 80.0),
            Column::new("时间", 120.0),
        ];
        assert_eq!(widths(&columns, 400, 1.0), [200, 80, 120]);
        assert_eq!(widths(&columns, 300, 1.0), [200, 80, 120], "窄了不挤");
        assert_eq!(widths(&columns, 517, 1.0), [317, 80, 120]);
        assert_eq!(widths(&columns, 800, 2.0), [400, 160, 240]);
        let both = [
            Column::new("名称", 200.0).grow(),
            Column::new("路径", 100.0).grow(),
        ];
        assert_eq!(
            widths(&both, 400, 1.0),
            [266, 134],
            "按设定的宽分，零头给最后一个"
        );
        let none = [Column::new("大小", 80.0)];
        assert_eq!(widths(&none, 300, 1.0), [80], "没有要的列就空着");
    }
}
