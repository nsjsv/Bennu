//! 列表和网格：几十万个条目也只生成看得见的那几行；滚动时挪像素，只画新露出来的行。网格是每行
//! 放好几格的列表，列数按宽度定；详细列表是每行分几列、上面钉着列头的列表（[`header`]）。选中由
//! 应用存着，点、框选、方向键怎么选由列表管（[`select`]）。

use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

use tondo::{FontWeight, Painter, Rect, Transfer};

pub use columns::{Column, SortOrder};
pub use outline::{Branch, Fold};

use super::press::Clicks;
use super::scroller::{Scroller, GUTTER};
use crate::element::{hash_key, Element, Key};
use crate::selection::Selection;
use crate::theme::Tone;
use crate::tree::NodeId;
use crate::units::{fill, Axis, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, PaintCx, Slot, Status,
    Widget,
};
use crate::widgets::text::{rich_text, span};
use cell::{cell, Fit, Mark};
use columns::{detail_row, natural_width};
use glow::Glows;
use header::{Table, HEADER_HEIGHT};
use lines::Lines;
use outline::{Outline, ShapeFn, ToggleAction};
use select::{ActivateAction, DragPayload, Gesture, SelectAction};

#[path = "list_cell.rs"]
pub(crate) mod cell;
#[path = "list_columns.rs"]
mod columns;
#[path = "list_glow.rs"]
pub(crate) mod glow;
#[path = "list_header.rs"]
mod header;
#[path = "list_keys.rs"]
mod keys;
#[path = "list_lines.rs"]
mod lines;
#[path = "list_marquee.rs"]
mod marquee;
#[path = "list_outline.rs"]
mod outline;
#[path = "list_select.rs"]
mod select;

/// 滚轮一格滚几行。
const ROWS_PER_STEP: f64 = 3.0;
/// 分组时组名那一行多高、组名离这一行下边多远（逻辑像素）：组名贴近它下面那组。
const TITLE_HEIGHT: f32 = 40.0;
const TITLE_BOTTOM: f32 = 8.0;
const TITLE_INSET: f32 = 12.0;

type RowBuilder<S> = Rc<dyn Fn(&S, usize) -> Element<S>>;
type RowKey<S> = Rc<dyn Fn(&S, usize) -> Key>;

/// 条目怎么生成：列表、网格一个条目一块内容；详细列表一个条目一行、每列一格，还有列头和横着滚。
enum Rows<S: 'static> {
    Items(RowBuilder<S>),
    Table(Box<Table<S>>),
}

pub struct List<S: 'static> {
    count: usize,
    /// 行高（逻辑像素）。
    row_height: f32,
    /// 网格的最小格宽（逻辑像素）；列表没有，一行一个条目、占满宽。
    cell_width: Option<f32>,
    /// 分组（应用给的组名、每组几个）；空的是不分组。
    groups: Rc<[(String, usize)]>,
    /// 上次排版的各行排在哪（列数、分组定了以后）：条目在第几行、第几列、多高按它算。
    lines: Lines,
    rows: Rows<S>,
    /// 条目是压平的树：每行前面的缩进、小箭头。
    outline: Option<Outline<S>>,
    key: Option<RowKey<S>>,
    background: Option<Tone>,
    frame: Frame,
    scroller: Scroller,
    /// 上次排版时上面钉着的列头多高（物理像素）：条目从它下面排起，只有它下面那块跟着滚。
    pinned: i32,
    /// 现在生成了哪些条目：第一个子控件是选中块，接着是这些条目（各包在一个格子里），再是看得见的
    /// 组名（`titles` 这几组），再是拉的框在看得见的各行上的那一条（`strips` 这几行），最后是钉着的
    /// 几个（[`List::tail`]）。
    items: Range<usize>,
    titles: Range<usize>,
    strips: Range<usize>,
    selection: Selection,
    on_select: Option<SelectAction<S>>,
    on_activate: Option<ActivateAction<S>>,
    payload: Option<DragPayload<S>>,
    /// 按下以后、松开之前这一下在干什么。
    gesture: Option<Gesture>,
    /// 拉着的框（物理像素，在内容里的位置，见 [`List::to_content`]）。
    band: Option<Rect>,
    clicks: Clicks,
    /// 选中、悬停的底色（会动的果冻块，[`glow`]）。
    glows: Glows,
    /// 指针在哪（物理像素，相对列表左上角）：内容在不动的指针底下滚过去时，悬停那块跟着换条目。
    pointer: Option<(f64, f64)>,
    /// 上次排版的格宽（物理像素）。
    cell_pixels: f64,
}

/// `count` 行、每行 `row_height` 逻辑像素高的列表，第 `index` 行由 `row` 生成。只生成看得见的
/// 那几行。行默认按位置认；条目会插入、删除、换顺序的，用 `.key(…)` 按条目认，悬停和动画才跟着
/// 条目走。底色的规矩和 [`crate::scroll`] 一样。
pub fn list<S: 'static>(
    count: usize,
    row_height: f32,
    row: impl Fn(&S, usize) -> Element<S> + 'static,
) -> List<S> {
    collection(count, row_height, None, Rows::Items(Rc::new(row)))
}

/// `count` 格的网格（图标视图）：每格至少 `cell.0` 宽、`cell.1` 高（逻辑像素），一行放得下几格就
/// 放几格，多出来的宽度平分给各格。其余和 [`list`] 一样。
pub fn grid<S: 'static>(
    count: usize,
    cell: (f32, f32),
    item: impl Fn(&S, usize) -> Element<S> + 'static,
) -> List<S> {
    collection(count, cell.1, Some(cell.0), Rows::Items(Rc::new(item)))
}

/// 详细列表：一行一个条目、分几列（名称、大小、时间），上面一行列头。第 `row` 行第 `column` 列
/// 的格子由 `cell` 生成，按列宽摆、按列的靠边放。列头钉在上面不跟着竖着滚；各列加起来比列表宽
/// 时横着滚（触控板横着滑、按着 Shift 转滚轮），列头跟着。其余和 [`list`] 一样。
pub fn details<S: 'static>(
    count: usize,
    row_height: f32,
    columns: Vec<Column>,
    cell: impl Fn(&S, usize, usize) -> Element<S> + 'static,
) -> List<S> {
    let table = Table::new(columns.into(), Rc::new(cell));
    collection(count, row_height, None, Rows::Table(Box::new(table)))
}

fn collection<S: 'static>(
    count: usize,
    row_height: f32,
    cell_width: Option<f32>,
    rows: Rows<S>,
) -> List<S> {
    List {
        count,
        row_height,
        cell_width,
        groups: Rc::from([]),
        lines: Lines::new(&[], count, 1, f64::from(row_height), 0.0),
        rows,
        outline: None,
        key: None,
        background: None,
        frame: Frame {
            width: fill(),
            height: fill(),
        },
        scroller: Scroller::new(Axis::Vertical),
        pinned: 0,
        items: 0..0,
        titles: 0..0,
        strips: 0..0,
        selection: Selection::default(),
        on_select: None,
        on_activate: None,
        payload: None,
        gesture: None,
        band: None,
        clicks: Clicks::default(),
        glows: Glows::new(),
        pointer: None,
        cell_pixels: 0.0,
    }
}

impl<S: 'static> List<S> {
    /// 第 `index` 行是哪个条目。
    pub fn key<K: Hash>(mut self, key: impl Fn(&S, usize) -> K + 'static) -> Self {
        self.key = Some(Rc::new(move |app, index| hash_key(&key(app, index))));
        self
    }

    /// 选中了哪些：底下垫强调色的淡底。只选一个时那块淡底换选中时滑过去；焦点换了滚到看得见。
    pub fn selection(mut self, selection: Selection) -> Self {
        self.selection = selection;
        self
    }

    /// 点、Ctrl 点、Shift 点、框选、方向键改了选中时做什么：应用存下来，下次描述用 `.selection` 带回来。
    /// 不给就是不能选，点击照常交给行里的内容。
    pub fn on_select(mut self, action: impl Fn(&mut S, Selection) + 'static) -> Self {
        self.on_select = Some(Rc::new(action));
        self
    }

    /// 双击、回车打开第几个。
    pub fn on_activate(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.on_activate = Some(Rc::new(action));
        self
    }

    /// 按住选中的拖开时拖走什么（选中的那些文件）。
    pub fn drag(mut self, payload: impl Fn(&S, &Selection) -> Transfer + 'static) -> Self {
        self.payload = Some(Rc::new(payload));
        self
    }

    /// 详细列表按第 `column` 列、`order` 方向排着：那一列的标题旁边一个小箭头。
    pub fn sorted(mut self, column: usize, order: SortOrder) -> Self {
        self.details_mut().sort = Some((column, order));
        self
    }

    /// 点列头时做什么（按那一列排，再点换方向）：应用排好，下次描述用 `.sorted` 带回来。
    pub fn on_sort(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.details_mut().on_sort = Some(Rc::new(action));
        self
    }

    /// 拖列头之间的缝时做什么：拖着每动一下报一次各列的宽（逻辑像素）。被拖的那列按指针改了
    /// （不窄于最小宽度），别的是它们这时排出来的宽（算上分到的多出来的宽）。应用照这些存下来、
    /// 不再给 `.grow()` 的话，每列照拖的宽排，被拖的缝跟着指针走；还留着 `.grow()` 的列照样分
    /// 多出来的宽，它右边的缝拖起来就只是这一列变宽、它变窄。
    pub fn on_resize(mut self, action: impl Fn(&mut S, &[f32]) + 'static) -> Self {
        self.details_mut().on_resize = Some(Rc::new(action));
        self
    }

    fn details_mut(&mut self) -> &mut Table<S> {
        match &mut self.rows {
            Rows::Table(table) => table,
            Rows::Items(_) => panic!("详细列表（`details`）才有列头"),
        }
    }

    fn table(&self) -> Option<&Table<S>> {
        match &self.rows {
            Rows::Table(table) => Some(table),
            Rows::Items(_) => None,
        }
    }

    /// 条目是压平的树（文件夹在原地展开）：`shape` 说第几行第几层、能不能展开、展没展开。内容前面按层
    /// 让出缩进，能展开的画个小箭头；详细列表里缩进和箭头在第一列。点箭头、在焦点上按 → ←（收着的
    /// 展开、展开着的收起）时调 `on_toggle`，应用展开或收起，给新的一串。展开着的再按 → 走到第一个
    /// 子项，别的按 ← 走到上一层。
    pub fn outline(
        mut self,
        shape: impl Fn(&S, usize) -> Branch + 'static,
        on_toggle: impl Fn(&mut S, usize) + 'static,
    ) -> Self {
        let shape: ShapeFn<S> = Rc::new(shape);
        let on_toggle: ToggleAction<S> = Rc::new(on_toggle);
        self.outline = Some(Outline { shape, on_toggle });
        self
    }

    /// 分组（按类型、按日期）：各组的组名和条目数，按条目的先后，加起来是全部条目。每组前面一整行
    /// 组名，组里的格子另起一行；选择、拉框、键盘照旧，上下键跨组时还在同一列。
    pub fn groups(mut self, groups: impl IntoIterator<Item = (impl Into<String>, usize)>) -> Self {
        let groups: Rc<[(String, usize)]> = groups
            .into_iter()
            .map(|(title, count)| (title.into(), count))
            .collect();
        let total: usize = groups.iter().map(|(_, count)| count).sum();
        assert_eq!(total, self.count, "各组的条目数加起来得是全部条目");
        self.groups = groups;
        self
    }

    pub fn background(mut self, tone: Tone) -> Self {
        self.background = Some(tone);
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.frame.height = height.into();
        self
    }

    /// 第 `index` 个条目，包在格子里：选了多个时格子自己画选中的底色。
    fn row(&self, app: &S, index: usize) -> Element<S> {
        let twig = |content| match &self.outline {
            Some(outline) => outline.twig(app, index, content),
            None => content,
        };
        let content = match &self.rows {
            Rows::Items(build) => twig(build(app, index)),
            Rows::Table(table) => {
                let cells = (0..table.columns.len())
                    .map(|column| match column {
                        0 => twig((table.cell)(app, index, column)),
                        _ => (table.cell)(app, index, column),
                    })
                    .collect();
                detail_row(table.columns.clone(), cells)
            }
        };
        let mut element = cell(content, self.fit(), self.mark(index));
        element.key = Some(match &self.key {
            Some(key) => key(app, index),
            None => index as Key,
        });
        element
    }

    fn fit(&self) -> Fit {
        match self.cell_width {
            Some(_) => Fit::Center,
            None => Fit::Fill,
        }
    }

    /// 第 `index` 格选中相关的样子：底色由 [`glow`] 的各块画，格子只画焦点的细边。
    fn mark(&self, index: usize) -> Mark {
        let selection = &self.selection;
        Mark {
            focus_ring: selection.cursor() == Some(index) && !selection.contains(index),
        }
    }

    /// 第 `index` 个条目的格子（生成了的话）。
    fn cell_node(&self, cx: &EventCx<'_, S>, index: usize) -> Option<NodeId> {
        self.items
            .contains(&index)
            .then(|| cx.tree.children(cx.node)[1 + index - self.items.start])
    }

    /// 指针下面是第几个条目：落在格子里排了东西的那块才算，格子之间的空白、滚到列头底下的不算。
    fn hit(&self, cx: &EventCx<'_, S>, x: f64, y: f64) -> Option<usize> {
        if y < f64::from(cx.bounds().y + self.pinned) {
            return None;
        }
        self.items.clone().find(|&index| {
            let cell = self.cell_node(cx, index).expect("生成了的条目");
            let content = cx.tree.children(cell)[0];
            cx.tree.bounds(content).contains(x, y)
        })
    }

    /// 窗口里的点在内容里的哪儿（物理像素，原点是第一个条目的左上角）：按现在滚到的地方算，
    /// 自动滚时排版还没跟上也对。
    fn to_content(&self, cx: &EventCx<'_, S>, (x, y): (f64, f64)) -> (f64, f64) {
        let bounds = cx.bounds();
        let across = self.table().map_or(0, |table| table.across.pixel_offset());
        (
            x - f64::from(bounds.x) + across as f64,
            y - f64::from(bounds.y + self.pinned) + self.scroller.pixel_offset() as f64,
        )
    }

    /// 条目和框后面钉着不跟着滚的子控件有几个：滑块；详细列表还有列头、横着的滑块。
    fn tail(&self) -> usize {
        match self.rows {
            Rows::Table(_) => 3,
            Rows::Items(_) => 1,
        }
    }

    /// 第 `group` 组的组名：组名淡一点，后面跟着几个，更淡。
    fn title(&self, group: usize) -> Element<S> {
        let (title, count) = &self.groups[group];
        let mut element: Element<S> = rich_text([
            span(title.as_str()).tone(Tone::Muted),
            span(format!("  {count}")).tone(Tone::Faint),
        ])
        .size(12.5)
        .weight(FontWeight::Semibold)
        .into();
        // 和条目的 key（下标或应用给的）、框的各条分开。
        element.key = Some(hash_key(&("group", group)));
        element
    }

    /// 生成的条目换成 `range` 这些：还在的留着，滚出去的删掉，滚进来的新建。
    /// 组名、拉的框的各条同理，按组、按行换。
    fn materialize(
        &mut self,
        cx: &mut LayoutCx<'_, S>,
        range: Range<usize>,
        titles: Range<usize>,
        strips: Range<usize>,
    ) {
        let children = cx.children();
        let (pill, tail) = (children[0], &children[children.len() - self.tail()..]);
        let old_titles = 1 + self.items.len();
        let old_strips = old_titles + self.titles.len();
        let slots: Vec<Slot<S>> = [Slot::Keep(pill)]
            .into_iter()
            .chain(
                range
                    .clone()
                    .map(|index| match self.items.contains(&index) {
                        true => Slot::Keep(children[1 + index - self.items.start]),
                        false => Slot::New(self.row(cx.app(), index)),
                    }),
            )
            .chain(
                titles
                    .clone()
                    .map(|group| match self.titles.contains(&group) {
                        true => Slot::Keep(children[old_titles + group - self.titles.start]),
                        false => Slot::New(self.title(group)),
                    }),
            )
            .chain(
                strips
                    .clone()
                    .map(|line| match self.strips.contains(&line) {
                        true => Slot::Keep(children[old_strips + line - self.strips.start]),
                        false => Slot::New(self.strip(line)),
                    }),
            )
            .chain(tail.iter().map(|node| Slot::Keep(*node)))
            .collect();
        cx.set_children(slots);
        self.items = range;
        self.titles = titles;
        self.strips = strips;
    }
}

impl<S: 'static> Widget<S> for List<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: List<S> = newer(newer_widget);
        let sizing = (self.count, self.row_height, self.frame, &self.groups);
        let incoming_sizing = (
            incoming.count,
            incoming.row_height,
            incoming.frame,
            &incoming.groups,
        );
        let mut change = Change::layout_if(&sizing, &incoming_sizing)
            | Change::paint_if(&self.background, &incoming.background);
        if self.selection != incoming.selection {
            // 焦点换了（方向键、应用自己选的）滚到看得见；拉框时焦点不跟着指针，不会和自动滚打架。
            let jumped = match incoming.selection.cursor() {
                Some(cursor) if Some(cursor) != self.selection.cursor() && cursor < self.count => {
                    let (top, _, _) = self.lines.place(cursor);
                    self.scroller
                        .reveal(top, top + f64::from(incoming.row_height))
                }
                _ => false,
            };
            self.glows
                .selection_changed(&self.selection, &incoming.selection, jumped);
            self.selection = incoming.selection;
            change |= Change::ANIMATE | Change::LAYOUT;
        }
        change |= Change::layout_if(&self.cell_width, &incoming.cell_width);
        match (&mut self.rows, incoming.rows) {
            (Rows::Table(table), Rows::Table(incoming)) => change |= table.merge(*incoming),
            (Rows::Items(build), Rows::Items(incoming)) => *build = incoming,
            (rows, incoming) => {
                change |= Change::LAYOUT;
                *rows = incoming;
            }
        }
        self.outline = incoming.outline;
        self.groups = incoming.groups;
        self.count = incoming.count;
        self.row_height = incoming.row_height;
        self.cell_width = incoming.cell_width;
        self.key = incoming.key;
        self.background = incoming.background;
        self.frame = incoming.frame;
        self.on_select = incoming.on_select;
        self.on_activate = incoming.on_activate;
        self.payload = incoming.payload;
        change
    }

    /// 应用状态变了：看得见的条目都重新生成，按 key 对上原来的，只动变了的。
    fn children(&mut self, app: &S) -> Children<S> {
        self.items = self.items.start.min(self.count)..self.items.end.min(self.count);
        let mut children = vec![self.glows.backdrop()];
        children.extend(self.items.clone().map(|index| self.row(app, index)));
        self.titles =
            self.titles.start.min(self.groups.len())..self.titles.end.min(self.groups.len());
        children.extend(self.titles.clone().map(|group| self.title(group)));
        // 松开时框已经收掉、还没重排：那几条也不要了。
        if self.band.is_none() {
            self.strips = 0..0;
        }
        children.extend(self.strips.clone().map(|line| self.strip(line)));
        if let Some(table) = self.table() {
            children.push(table.header(self.background));
        }
        children.push(self.scroller.thumb_element());
        if let Some(table) = self.table() {
            children.push(table.across.thumb_element());
        }
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let row = f64::from(self.row_height * scale);
        let gutter = (GUTTER * scale).round();
        let view_width = (constraints.inside(self.frame, scale).max.width - gutter).max(0.0);
        // 详细列表：上面让出列头；各列加起来比看得见的宽就按各列加起来排，横着滚。
        let (pinned, natural_width) = match self.table() {
            Some(table) => (
                (HEADER_HEIGHT * scale).round(),
                natural_width(&table.columns, scale) as f32,
            ),
            None => (0.0, 0.0),
        };
        let width = view_width.max(natural_width);
        let columns = match self.cell_width {
            Some(cell) => ((width / (cell * scale)).floor() as usize).max(1),
            None => 1,
        };
        let sizes: Vec<usize> = self.groups.iter().map(|(_, count)| *count).collect();
        let title_height = if sizes.is_empty() { 0.0 } else { TITLE_HEIGHT };
        self.lines = Lines::new(
            &sizes,
            self.count,
            columns,
            f64::from(self.row_height),
            f64::from(title_height),
        );
        let cell = f64::from(width) / columns as f64;
        let content = self.lines.height();
        let natural = Extent::new(
            constraints.max.width,
            (content * f64::from(scale)) as f32 + pinned,
        );
        let own = constraints.fit(self.frame, natural, scale);
        // 横着的滚动条压在最下面一条上：竖着多滚这么一点，最后一行能滚到它上面。
        let below = if natural_width > view_width {
            gutter
        } else {
            0.0
        };
        let visible = (own.height - pinned).max(0.0);
        let offset =
            self.scroller
                .arrange(content, f64::from((visible - below) / scale), scale) as f64;
        let across = match &mut self.rows {
            Rows::Table(table) => table.across.arrange(
                f64::from(natural_width / scale),
                f64::from(view_width / scale),
                scale,
            ),
            Rows::Items(_) => 0,
        };
        self.pinned = pinned as i32;
        let origin = (-(across as f64), f64::from(pinned) - offset);
        let unit = f64::from(scale);
        let lines = self
            .lines
            .lines_between(offset / unit, (offset + f64::from(visible)) / unit);
        let range = self.lines.items_in(&lines);
        let titles = self.lines.titles_in(&lines);
        let strips = self.band_rows(lines);
        if range != self.items || titles != self.titles || strips != self.strips {
            self.materialize(cx, range, titles, strips);
        }
        let children = cx.children();
        let item_constraints = Constraints::tight(cell as f32, row as f32);
        let titles_at = 1 + self.items.len();
        let strips = titles_at + self.titles.len();
        let tail = children.len() - self.tail();
        for (index, child) in self.items.clone().zip(&children[1..titles_at]) {
            let (top, _, column) = self.lines.place(index);
            cx.measure(*child, item_constraints);
            cx.place(
                *child,
                (column as f64 * cell + origin.0) as f32,
                (top * unit + origin.1) as f32,
            );
        }
        let inset = (TITLE_INSET * scale).round();
        for (group, child) in self.titles.clone().zip(&children[titles_at..strips]) {
            let room = (width - 2.0 * inset).max(0.0);
            let size = cx.measure(*child, Constraints::new(room, title_height * scale));
            let bottom = (self.lines.title_top(group) + f64::from(title_height)) * unit;
            cx.place(
                *child,
                (f64::from(inset) + origin.0) as f32,
                (bottom - f64::from(TITLE_BOTTOM * scale + size.height) + origin.1).round() as f32,
            );
        }
        self.cell_pixels = cell;
        self.sync_glows();
        // 内容在不动的指针底下滚过去了：悬停那块换到现在指针下面的条目。
        if let Some((x, y)) = self.pointer {
            let under = (y >= f64::from(pinned))
                .then(|| self.item_under((x - origin.0, y - origin.1)))
                .flatten();
            self.hover_over(under);
        }
        self.place_glows(cx, children[0], origin);
        if !self.glows.is_settled() {
            cx.animate();
        }
        self.place_strips(cx, &children[strips..tail], origin);
        let (right, bottom) = (own.width.round() as i32, own.height.round() as i32);
        let gutter = gutter as i32;
        match &mut self.rows {
            Rows::Table(table) => {
                let header = children[tail];
                cx.measure(header, Constraints::tight(width, pinned));
                cx.place(header, origin.0 as f32, 0.0);
                let vertical =
                    Rect::from_edges(right - gutter, self.pinned, right, bottom - below as i32);
                self.scroller.place_thumb(cx, children[tail + 1], vertical);
                let horizontal = Rect::from_edges(0, bottom - gutter, right - gutter, bottom);
                table.across.place_thumb(cx, children[tail + 2], horizontal);
            }
            Rows::Items(_) => {
                let vertical = Rect::from_edges(right - gutter, 0, right, bottom);
                self.scroller.place_thumb(cx, children[tail], vertical);
            }
        }
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let color = self
            .background
            .map_or(cx.window, |tone| cx.theme.palette.tone(tone));
        painter.clear(cx.bounds, color);
    }

    fn overflow(&self) -> Overflow {
        Overflow::Scroll
    }

    fn scroll_area(&self, bounds: Rect) -> Rect {
        Rect::from_edges(
            bounds.x,
            bounds.y + self.pinned,
            bounds.right(),
            bounds.bottom(),
        )
    }

    fn focusable(&self) -> bool {
        self.on_select.is_some()
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        // 悬停那块跟着指针：先记下指针，不拦着别的处理。
        match *event {
            Event::PointerMoved { x, y } => {
                let bounds = cx.bounds();
                self.pointer = Some((x - f64::from(bounds.x), y - f64::from(bounds.y)));
                let under = (y >= f64::from(bounds.y + self.pinned))
                    .then(|| self.item_under(self.to_content(cx, (x, y))))
                    .flatten();
                self.hover_over(under);
                cx.invalidate(Change::ANIMATE);
            }
            Event::Hovered(false) => {
                self.pointer = None;
                self.hover_over(None);
            }
            _ => {}
        }
        let step = ROWS_PER_STEP * f64::from(self.row_height);
        if self.scroller.event(event, cx, step) == Status::Handled {
            return Status::Handled;
        }
        if let Rows::Table(table) = &mut self.rows {
            if table.across.event(event, cx, step) == Status::Handled {
                return Status::Handled;
            }
        }
        self.select_event(event, cx)
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let mut scrolled = self.scroller.animate(seconds);
        if let Rows::Table(table) = &mut self.rows {
            let across = table.across.animate(seconds);
            scrolled.change |= across.change;
            scrolled.running |= across.running;
        }
        self.glows.step(seconds);
        // 底色在排版时摆：走到了新的样子才要重排。
        let moved = self.glows.moved(self.glow_unit());
        Animation {
            change: scrolled.change | if moved { Change::LAYOUT } else { Change::NONE },
            running: scrolled.running || !self.glows.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic List);
