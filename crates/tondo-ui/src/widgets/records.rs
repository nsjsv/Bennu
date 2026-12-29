//! 一大张只读的表（CSV、数据库的行）：一格一行字，每列和它最宽的那一格一样宽，表头钉在上面，下面的上下左右都能滚。
//! 格子不是控件：只排、只画看得见的那几格，几万格和几十格一样快。

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use tondo::accesskit::{Node, Role};
use tondo::{
    line_height, Axis, FontWeight, Key, KeyInput, Modifiers, Painter, PointerButton, Rect,
    TextLine, TextSystem,
};

use super::layout::RULE_ALPHA;
use super::scroll::WHEEL_STEP;
use super::scroller::{Scroller, GUTTER};
use crate::element::Element;
use crate::theme::{Corner, TextSize};
use crate::units::{fill, Constraints, Extent, Frame};
use crate::widget::{
    access_rect, newer, AccessCx, Animation, Change, Event, EventCx, LayoutCx, Overflow, PaintCx,
    Status, Widget,
};

/// 格子里的字离格子边多远（逻辑像素：左右、上下）。
const CELL_PADDING: (f32, f32) = (10.0, 6.0);
/// 一格两头各留多少个字，中间的换成省略号：表是扫一眼的，一格长文章不能把别的列挤到几屏以外。
const KEPT_CHARACTERS: usize = 64;
const HEADER_WEIGHT: FontWeight = FontWeight::Semibold;

/// 表里的字。切格子、数用到了哪些字都在建的时候做完：在后台建，界面上只借用。
pub struct Records {
    /// 一行行的格子连起来，第一行是表头。
    text: String,
    /// 每一格在 `text` 里到哪为止。
    cell_ends: Vec<usize>,
    /// 每一行到第几格为止。
    row_ends: Vec<usize>,
    columns: usize,
    /// 用到的字各一个，中间隔着空格：量它一遍就知道每一格多宽，不用一格格排。
    characters: String,
}

impl Records {
    /// `rows` 的第一行是表头。短的行后面空着。
    pub fn new<Row>(rows: impl IntoIterator<Item = Row>) -> Self
    where
        Row: IntoIterator,
        Row::Item: AsRef<str>,
    {
        let mut records = Self {
            text: String::new(),
            cell_ends: Vec::new(),
            row_ends: Vec::new(),
            columns: 0,
            characters: String::new(),
        };
        for row in rows {
            let first = records.cell_ends.len();
            for cell in row {
                push_shortened(&mut records.text, cell.as_ref());
                records.cell_ends.push(records.text.len());
            }
            let end = records.cell_ends.len();
            records.row_ends.push(end);
            records.columns = records.columns.max(end - first);
        }
        let used: HashSet<char> = records.text.chars().collect();
        for character in used {
            records.characters.extend([character, ' ']);
        }
        records
    }

    /// 表头下面有几行。
    pub fn len(&self) -> usize {
        self.row_ends.len().saturating_sub(1)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 第 `row` 行的各格，第 0 行是表头。
    pub fn row(&self, row: usize) -> impl Iterator<Item = &str> {
        self.cells_of(row).map(|cell| self.cell(cell))
    }

    fn cells_of(&self, row: usize) -> Range<usize> {
        let start = row.checked_sub(1).map_or(0, |above| self.row_ends[above]);
        start..self.row_ends[row]
    }

    fn cell(&self, index: usize) -> &str {
        let start = index
            .checked_sub(1)
            .map_or(0, |before| self.cell_ends[before]);
        &self.text[start..self.cell_ends[index]]
    }

    /// 第 `row` 行第 `column` 列写着什么；短的行后面的、空着的没有。
    fn written(&self, row: usize, column: usize) -> Option<&str> {
        let index = self.cells_of(row).nth(column)?;
        Some(self.cell(index)).filter(|cell| !cell.is_empty())
    }
}

impl std::fmt::Debug for Records {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rows = (0..self.row_ends.len()).map(|row| self.row(row).collect::<Vec<_>>());
        formatter.debug_list().entries(rows).finish()
    }
}

/// 换行、Tab 写成空格：一格只有一行。
fn push_shortened(text: &mut String, cell: &str) {
    let one_line = |part: &str| {
        let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
        part.replace(breaks, " ")
    };
    let head = cell.char_indices().nth(KEPT_CHARACTERS);
    let tail = cell.char_indices().rev().nth(KEPT_CHARACTERS - 1);
    match (head, tail) {
        (Some((head, _)), Some((tail, _))) if head < tail => {
            text.push_str(&one_line(&cell[..head]));
            text.push('…');
            text.push_str(&one_line(&cell[tail..]));
        }
        _ => text.push_str(&one_line(cell)),
    }
}

/// 某个字号、粗细下每个字多宽（物理像素）。
struct Advances {
    /// 按码位放着头 65536 个：整张表的字要逐个加起来，查一个得快。
    common: Vec<f32>,
    rare: HashMap<char, f32>,
}

impl Advances {
    fn measured(text: &mut TextSystem, characters: &str, size: f32, weight: FontWeight) -> Self {
        let mut advances = Self {
            common: vec![0.0; 1 << 16],
            rare: HashMap::new(),
        };
        for (start, width) in text.line(characters, size, weight).advances() {
            let character = characters[start..].chars().next().expect("字形都有来处");
            match advances.common.get_mut(character as usize) {
                Some(slot) => *slot = width,
                None => {
                    advances.rare.insert(character, width);
                }
            }
        }
        advances
    }

    /// 没有自己的字形的（叠在前一个字上的音调）不占地方。
    fn width(&self, text: &str) -> f32 {
        let one = |character: char| match self.common.get(character as usize) {
            Some(width) => *width,
            None => self.rare.get(&character).copied().unwrap_or(0.0),
        };
        text.chars().map(one).sum()
    }
}

/// 一张只读的表，占满给它的地方。拿着键盘时方向键、翻页键、Home、End 都能滚。`records` 换成另一份才重新量列宽。
pub fn records<S: 'static>(records: Arc<Records>) -> Element<S> {
    let widget = RecordsView {
        records,
        down: Scroller::new(Axis::Vertical),
        across: Scroller::new(Axis::Horizontal),
        measured_at: None,
        edges: vec![0],
        row_height: 0,
        offset: (0, 0),
        room: (0, 0),
        rows: 0..0,
        columns: 0..0,
        lines: HashMap::new(),
    };
    let bars = vec![widget.down.thumb_element(), widget.across.thumb_element()];
    Element::with_children(widget, bars)
}

struct RecordsView {
    records: Arc<Records>,
    down: Scroller,
    across: Scroller,
    /// 下面几样是按哪个字号（物理像素）量的；换了一份表还没量的没有。
    measured_at: Option<f32>,
    /// 各列的左边（物理像素），最后多一个是最后一列的右边。
    edges: Vec<i32>,
    row_height: i32,
    /// 上次排版时横着、竖着滚了多少，滚动条以外露着多宽、多高（连表头，物理像素）。
    offset: (i32, i32),
    room: (i32, i32),
    /// 露着表头下面的哪几行、哪几列。
    rows: Range<usize>,
    columns: Range<usize>,
    /// 露着的各格排好的字，按（行，列）；第 0 行是表头。
    lines: HashMap<(usize, usize), TextLine>,
}

impl RecordsView {
    fn measure(&mut self, text: &mut TextSystem, size: f32, scale: f32) {
        let characters = &self.records.characters;
        let heading = Advances::measured(text, characters, size, HEADER_WEIGHT);
        let body = Advances::measured(text, characters, size, FontWeight::Regular);
        let mut widths = vec![0.0_f32; self.records.columns];
        for row in 0..self.records.row_ends.len() {
            let advances = if row == 0 { &heading } else { &body };
            for (width, cell) in widths.iter_mut().zip(self.records.row(row)) {
                *width = width.max(advances.width(cell));
            }
        }
        let (pad_x, pad_y) = (CELL_PADDING.0 * scale, CELL_PADDING.1 * scale);
        self.edges.truncate(1);
        let mut right = 0;
        for width in widths {
            right += (width + 2.0 * pad_x).ceil() as i32;
            self.edges.push(right);
        }
        self.row_height = (line_height(size) + 2.0 * pad_y).ceil() as i32;
        self.lines.clear();
        self.measured_at = Some(size);
    }

    fn content(&self) -> (i32, i32) {
        let width = *self.edges.last().expect("总有最左边");
        (width, self.records.len() as i32 * self.row_height)
    }

    /// 露着的各行：表头，再是下面的。
    fn shown_rows(&self) -> impl Iterator<Item = usize> + use<> {
        std::iter::once(0).chain(self.rows.start + 1..self.rows.end + 1)
    }

    /// 第 `row` 行露着的、写了字的各格，和各在哪（相对控件左上角）。
    fn shown_cells(&self, row: usize) -> impl Iterator<Item = (usize, Rect, &TextLine)> {
        self.columns.clone().filter_map(move |column| {
            let line = self.lines.get(&(row, column))?;
            let (left, right) = (self.edges[column], self.edges[column + 1]);
            let (x, y) = (left - self.offset.0, self.row_top(row));
            let area = Rect::new(x, y, right - left, self.row_height);
            Some((column, area, line))
        })
    }

    fn draw_row(&self, row: usize, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let pad = |logical: f32| (logical * cx.scale).round() as i32;
        let x = cx.bounds.x + pad(CELL_PADDING.0);
        let y = cx.bounds.y + pad(CELL_PADDING.1);
        let ink = cx.theme.palette.text;
        for (_, area, line) in self.shown_cells(row) {
            line.draw(painter, cx.text, x + area.x, y + area.y, ink);
        }
    }

    /// 第 `row` 行的上沿（第 0 行是表头，钉在上面不滚）。
    fn row_top(&self, row: usize) -> i32 {
        match row {
            0 => 0,
            _ => row as i32 * self.row_height - self.offset.1,
        }
    }

    fn offsets(&self) -> (i64, i64) {
        (self.across.pixel_offset(), self.down.pixel_offset())
    }

    fn key(&mut self, input: &KeyInput) -> Status {
        // 带着修饰键的是外面的快捷键。
        if input.modifiers != Modifiers::default() {
            return Status::Ignored;
        }
        let row = f64::from(self.row_height) / f64::from(self.down.scale());
        match input.key {
            Key::Up => self.down.step(-row),
            Key::Down => self.down.step(row),
            Key::Left => self.across.step(-WHEEL_STEP),
            Key::Right => self.across.step(WHEEL_STEP),
            key if self.down.page(key) => {}
            _ => return Status::Ignored,
        }
        Status::Handled
    }

    /// 滚动了：格子、表头的底、行间的线都是自己画的，要重画。
    fn scrolled(&self, before: (i64, i64)) -> Change {
        match self.offsets() == before {
            true => Change::NONE,
            false => Change::PAINT,
        }
    }
}

impl<S: 'static> Widget<S> for RecordsView {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: RecordsView = newer(newer_widget);
        if Arc::ptr_eq(&self.records, &incoming.records) {
            return Change::NONE;
        }
        self.records = incoming.records;
        self.measured_at = None;
        Change::LAYOUT | Change::PAINT
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let size = cx.font_px(cx.theme().text.of(TextSize::Body));
        if self.measured_at != Some(size) {
            self.measure(cx.text(), size, scale);
        }
        let own = constraints.max;
        let (width, height) = (own.width.round() as i32, own.height.round() as i32);
        let content = self.content();
        let header = self.row_height;
        let gutter = (GUTTER * scale).round() as i32;
        // 右边留了滚动条，横着可能就放不下了；下面留了也一样。
        let across_at = |right: i32| if content.0 > width - right { gutter } else { 0 };
        let down_at = |bottom: i32| {
            if content.1 > height - header - bottom {
                gutter
            } else {
                0
            }
        };
        let right = down_at(across_at(0));
        let bottom = across_at(right);
        self.room = (width - right, height - bottom);
        let logical = |pixels: i32| f64::from(pixels) / f64::from(scale);
        let below = (self.room.1 - header).max(0);
        self.offset = (
            self.across
                .arrange(logical(content.0), logical(self.room.0), scale) as i32,
            self.down.arrange(logical(content.1), logical(below), scale) as i32,
        );
        let [down_bar, across_bar] = cx.children()[..] else {
            unreachable!("两条滚动条");
        };
        let beside = Rect::from_edges(width - right, header, width, height - bottom);
        self.down.place_thumb(cx, down_bar, beside);
        let under = Rect::from_edges(0, height - bottom, width - right, height);
        self.across.place_thumb(cx, across_bar, under);

        let until = self.offset.1 + below;
        let last_row = (until as usize).div_ceil(header as usize);
        self.rows = (self.offset.1 / header) as usize..last_row.min(self.records.len());
        let (from, to) = (self.offset.0, self.offset.0 + self.room.0);
        let first_column = self.edges.partition_point(|edge| *edge <= from) - 1;
        let last_column = self.edges.partition_point(|edge| *edge < to);
        self.columns = first_column..last_column.min(self.records.columns);
        let mut kept = std::mem::take(&mut self.lines);
        for row in self.shown_rows() {
            let weight = if row == 0 {
                HEADER_WEIGHT
            } else {
                FontWeight::Regular
            };
            for column in self.columns.clone() {
                let Some(words) = self.records.written(row, column) else {
                    continue;
                };
                let line = kept
                    .remove(&(row, column))
                    .unwrap_or_else(|| cx.text().line(words, size, weight));
                self.lines.insert((row, column), line);
            }
        }
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let bounds = cx.bounds;
        let palette = &cx.theme.palette;
        let left = bounds.x - self.offset.0;
        let right = left + self.content().0;
        let header = bounds.y + self.row_height;
        let edge = bounds.x + self.room.0;
        let below = Rect::from_edges(bounds.x, header, edge, bounds.y + self.room.1);
        let mut body = painter.clipped(below);
        // 行与行之间一道线，最后一行下面不画。
        let thickness = cx.px(1.0).round().max(1.0) as i32;
        let line = palette.outline.faded(RULE_ALPHA);
        for row in self.shown_rows().skip(1) {
            if row < self.records.len() {
                let y = bounds.y + self.row_top(row + 1) - thickness / 2;
                body.fill_rect(Rect::from_edges(left, y, right, y + thickness), line);
            }
            self.draw_row(row, &mut body, cx);
        }
        let mut top = painter.clipped(Rect::from_edges(bounds.x, bounds.y, edge, header));
        let head = Rect::from_edges(left, bounds.y, right, header);
        let radius = cx
            .px(cx.theme.radius.of(Corner::Inner))
            .min(head.height as f32 / 2.0);
        top.fill_rounded_rect(head, radius, palette.raised);
        self.draw_row(0, &mut top, cx);
    }

    fn overflow(&self) -> Overflow {
        Overflow::Clip
    }

    fn focusable(&self) -> bool {
        true
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if let Event::Key(input) = event {
            let status = self.key(input);
            if status == Status::Handled {
                cx.invalidate(Change::ANIMATE);
            }
            return status;
        }
        let before = self.offsets();
        let status = match self.down.event(event, cx, WHEEL_STEP) {
            Status::Handled => Status::Handled,
            Status::Ignored => self.across.event(event, cx, WHEEL_STEP),
        };
        cx.invalidate(self.scrolled(before));
        // 滚动条不要的一下落在格子上：键盘归这张表。
        let pressed = matches!(
            event,
            Event::PointerPressed {
                button: PointerButton::Primary,
                ..
            }
        );
        if pressed && status == Status::Ignored {
            cx.request_focus();
            return Status::Handled;
        }
        status
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let before = self.offsets();
        let mut animation = self.down.animate(seconds);
        let across = self.across.animate(seconds);
        animation.running |= across.running;
        animation.change |= across.change | self.scrolled(before);
        animation
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<Node> {
        let mut node = Node::new(Role::Table);
        node.set_row_count(self.records.len());
        node.set_column_count(self.records.columns);
        Some(node)
    }

    /// 露着的各格。
    fn accessible_parts(&self, cx: &AccessCx<'_, S>) -> Vec<Node> {
        let bounds = cx.bounds();
        let cells = |row| {
            self.shown_cells(row).map(move |(column, area, _)| {
                let role = if row == 0 {
                    Role::ColumnHeader
                } else {
                    Role::Cell
                };
                let mut node = Node::new(role);
                let words = self.records.written(row, column);
                node.set_label(words.expect("排了字的都有字"));
                node.set_bounds(access_rect(area.translate(bounds.x, bounds.y)));
                node
            })
        };
        self.shown_rows().flat_map(cells).collect()
    }
}
