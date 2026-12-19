//! 表格：几行几列，每列和它最宽的那一格一样宽（格子里的字不折行），表头垫一层底、行间一道细线，不画竖线。
//! 比给的地方宽时自己横着滚（按着 Shift 转滚轮、触控板横着滑、拖下面的滚动条），竖着的滚动照旧交给外面。

use tondo::{Axis, Painter, Rect};

use super::layout::{space, RULE_ALPHA};
use super::scroll::WHEEL_STEP;
use super::scroller::{Scroller, GUTTER};
use crate::element::Element;
use crate::theme::Corner;
use crate::units::{fill, Align, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Event, EventCx, LayoutCx, Overflow, PaintCx, Status, Widget,
};

/// 格子里的字离格子边多远（逻辑像素：左右、上下）。
const CELL_PADDING: (f32, f32) = (10.0, 6.0);

pub struct Table<S: 'static> {
    props: TableProps,
    /// 一行行的格子连起来（表头那一行在最前），每行一样多：短的行补了空格子。
    cells: Vec<Element<S>>,
}

#[derive(Clone, Debug, PartialEq)]
struct TableProps {
    columns: usize,
    /// 每一列怎么对齐；没给的靠左。
    aligns: Vec<Align>,
}

/// 一张表：`header` 是表头那一行，`rows` 是下面的各行。格子按内容宽，别给它们占满的宽。
pub fn table<S: 'static>(header: Vec<Element<S>>, rows: Vec<Vec<Element<S>>>) -> Table<S> {
    let columns = rows.iter().map(Vec::len).fold(header.len(), usize::max);
    let mut cells = Vec::with_capacity(columns * (rows.len() + 1));
    for row in std::iter::once(header).chain(rows) {
        let missing = columns - row.len();
        cells.extend(row);
        cells.extend((0..missing).map(|_| space(0.0, 0.0).into()));
    }
    Table {
        props: TableProps {
            columns,
            aligns: Vec::new(),
        },
        cells,
    }
}

impl<S: 'static> Table<S> {
    /// 每一列怎么对齐（数字靠右）。
    pub fn align(mut self, aligns: Vec<Align>) -> Self {
        self.props.aligns = aligns;
        self
    }
}

impl<S: 'static> From<Table<S>> for Element<S> {
    fn from(table: Table<S>) -> Self {
        let widget = TableWidget {
            props: table.props,
            across: Scroller::new(Axis::Horizontal),
            row_bottoms: Vec::new(),
            content_width: 0,
            offset: 0,
        };
        let mut children = table.cells;
        children.push(widget.across.thumb_element());
        Element::with_children(widget, children)
    }
}

struct TableWidget {
    props: TableProps,
    across: Scroller,
    /// 上次排版时每行的下沿（物理像素，相对表格顶上）：画表头的底、行间的线用。
    row_bottoms: Vec<i32>,
    /// 所有列加起来多宽（物理像素）。
    content_width: i32,
    /// 上次排版时横着滚了多少（物理像素）：表头的底、行间的线跟着格子挪。
    offset: i32,
}

impl TableWidget {
    /// 横着滚动了：格子是框架挪的，表头的底、行间的线是自己画的，要重画。
    fn scrolled(&self, before: i64) -> Change {
        match self.across.pixel_offset() == before {
            true => Change::NONE,
            false => Change::PAINT,
        }
    }
}

impl<S: 'static> Widget<S> for TableWidget {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: TableWidget = newer(newer_widget);
        let change = Change::layout_if(&self.props, &incoming.props);
        self.props = incoming.props;
        change
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: Length::Hug,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let children = cx.children();
        let Some((&rail, cells)) = children.split_last() else {
            return Extent::ZERO;
        };
        let columns = self.props.columns.max(1);
        let (pad_x, pad_y) = (CELL_PADDING.0 * scale, CELL_PADDING.1 * scale);
        let loose = Constraints::new(f32::INFINITY, f32::INFINITY);
        let sizes: Vec<Extent> = cells.iter().map(|cell| cx.measure(*cell, loose)).collect();
        let mut widths = vec![0.0_f32; columns];
        for (index, size) in sizes.iter().enumerate() {
            let column = &mut widths[index % columns];
            *column = column.max(size.width.ceil() + 2.0 * pad_x);
        }
        let content_width: f32 = widths.iter().sum();
        let room = constraints.max.width;
        let gutter = match content_width > room {
            true => (GUTTER * scale).round(),
            false => 0.0,
        };
        let offset = self.across.arrange(
            f64::from(content_width / scale),
            f64::from(room / scale),
            scale,
        ) as f32;
        self.offset = offset as i32;
        self.row_bottoms.clear();
        let mut top = 0.0_f32;
        for (row, sizes) in sizes.chunks(columns).enumerate() {
            let height = sizes
                .iter()
                .fold(0.0_f32, |tallest, size| tallest.max(size.height));
            let mut left = -offset;
            for (column, size) in sizes.iter().enumerate() {
                let align = self.props.aligns.get(column).copied().unwrap_or_default();
                let inner = widths[column] - 2.0 * pad_x;
                let x = left + pad_x + align.offset(inner, size.width);
                cx.place(cells[row * columns + column], x.round(), top + pad_y);
                left += widths[column];
            }
            top += (height + 2.0 * pad_y).ceil();
            self.row_bottoms.push(top as i32);
        }
        self.content_width = content_width.round() as i32;
        let own = constraints.fit(
            Widget::<S>::frame(self),
            Extent::new(content_width, top + gutter),
            scale,
        );
        let (width, height) = (own.width.round() as i32, own.height.round() as i32);
        let strip = Rect::from_edges(0, height - gutter as i32, width, height);
        self.across.place_thumb(cx, rail, strip);
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let bounds = cx.bounds;
        let palette = &cx.theme.palette;
        let left = bounds.x - self.offset;
        let right = left + self.content_width;
        let Some((&header, rows)) = self.row_bottoms.split_first() else {
            return;
        };
        let head = Rect::from_edges(left, bounds.y, right, bounds.y + header);
        let radius = cx
            .px(cx.theme.radius.of(Corner::Inner))
            .min(head.height as f32 / 2.0);
        painter.fill_rounded_rect(head, radius, palette.raised);
        // 行与行之间一道线，最后一行下面不画。
        let thickness = cx.px(1.0).round().max(1.0) as i32;
        let line = palette.outline.with_alpha(RULE_ALPHA);
        for bottom in rows.iter().rev().skip(1) {
            let y = bounds.y + bottom - thickness / 2;
            painter.fill_rect(Rect::from_edges(left, y, right, y + thickness), line);
        }
    }

    fn overflow(&self) -> Overflow {
        Overflow::Clip
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let before = self.across.pixel_offset();
        let status = self.across.event(event, cx, WHEEL_STEP);
        cx.invalidate(self.scrolled(before));
        status
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let before = self.across.pixel_offset();
        let mut animation = self.across.animate(seconds);
        animation.change |= self.scrolled(before);
        animation
    }
}
