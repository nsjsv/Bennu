//! 列表和网格：几十万个条目也只生成看得见的那几行；滚动时挪像素，只画新露出来的行。网格是每行
//! 放好几格的列表，列数按宽度定；详细列表是每行分几列、上面钉着列头的列表（[`header`]）。选中由
//! 应用存着，点、框选、方向键怎么选由列表管（[`select`]）。

use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use tondo::{accesskit, Painter, PointerShape, Rect, Transfer};

pub use columns::{Column, SortOrder};
pub use course::filmstrip;
pub use outline::{Branch, Fold};
pub use shown::ScrollMotion;
pub use weave::Unfolded;

use super::menu_item::MenuItem;
use super::press::Clicks;
use super::scroller::{slid_out, Scroller, GUTTER};
use crate::element::{Element, Key};
use crate::selection::Selection;
use crate::units::{fill, Axis, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, PaintCx,
    Pressed, Status, Widget,
};
use band::Bands;
use columns::natural_width;
use course::Course;
use dress::Dress;
use drops::{DropInto, LandingItem, RestAction, Resting};
use glow::Glows;
use header::{Table, HEADER_HEIGHT};
use hover::{HoverAction, MiddleAction};
use keys::{FocusAction, ShortcutKeys};
use lines::Lines;
use motion::{key_at, Arrangement, Motion, Order, Rearrangement, Seat};
use moves::{MoveAction, Moving};
use outline::{Outline, ShapeFn, ToggleAction};
use select::{ActivateAction, BlankAction, DragPayload, Gesture, SelectAction, SettledAction};
use shown::{Report, ShownAction};
use weave::Weave;

#[path = "list_again.rs"]
mod again;
#[path = "list_band.rs"]
mod band;
#[path = "list_cell.rs"]
pub(crate) mod cell;
#[path = "list_columns.rs"]
mod columns;
#[path = "list_course.rs"]
mod course;
#[path = "list_dress.rs"]
mod dress;
#[path = "list_drop.rs"]
mod drops;
#[path = "list_glow.rs"]
pub(crate) mod glow;
#[path = "list_header.rs"]
pub(crate) mod header;
#[path = "list_hover.rs"]
mod hover;
#[path = "list_keys.rs"]
mod keys;
#[path = "list_lines.rs"]
mod lines;
#[path = "list_marquee.rs"]
mod marquee;
#[path = "list_motion.rs"]
mod motion;
#[path = "list_move.rs"]
mod moves;
#[path = "list_nodes.rs"]
mod nodes;
#[path = "list_outline.rs"]
mod outline;
#[path = "list_rail.rs"]
mod rail;
#[path = "list_select.rs"]
mod select;
#[path = "list_shown.rs"]
mod shown;
#[path = "list_stripes.rs"]
mod stripes;
#[path = "list_trip.rs"]
mod trip;
#[path = "list_weave.rs"]
mod weave;

/// 滚轮一格滚几行。
const ROWS_PER_STEP: f64 = 3.0;
/// 分组时组名那一行多高、组名离这一行下边多远（逻辑像素）：组名贴近它下面那组。
const TITLE_HEIGHT: f32 = 40.0;
const TITLE_BOTTOM: f32 = 8.0;
const TITLE_INSET: f32 = 12.0;

type RowBuilder<S> = Rc<dyn Fn(&S, usize) -> Element<S>>;

/// 条目怎么生成：列表、网格一个条目一块内容；详细列表一个条目一行、每列一格，还有列头和横着滚。
enum Rows<S: 'static> {
    Items(RowBuilder<S>),
    Table(Box<Table<S>>),
}

/// 光标那一项要不要露出来、怎么露。
#[derive(Clone, Copy, PartialEq, Eq)]
enum CursorDue {
    /// 不用。
    Shown,
    /// 这种看法还没排过有条目的版：直接到位。
    Arriving,
    /// 换了焦点（方向键、应用自己选的）：滑过去。
    Moved,
}

pub struct List<S: 'static> {
    count: usize,
    /// 行高（逻辑像素）。
    row_height: f32,
    /// 网格的最小格宽（逻辑像素）；列表没有，一行一个条目、占满宽。
    cell_width: Option<f32>,
    /// 分组（应用给的组名、每组几个）；空的是不分组。
    groups: Rc<[(String, usize)]>,
    /// 只给人看、不能选的几段（[`List::inert`]），从小到大：应用给的，按格算的。
    inert_items: Rc<[Range<usize>]>,
    inert: Rc<[Range<usize>]>,
    /// 网格里就地展开着的文件夹（[`List::unfolded`]），第几格是第几个条目，各层底（[`band`]）；正拉开的那一段要露出来的
    /// 滚到哪（物理像素），这一趟里那么远的也先生成着。
    unfolded: Rc<[Unfolded]>,
    weave: Rc<Weave>,
    bands: Bands,
    unfolding_to: Option<f64>,
    striped: bool,
    /// 条纹的底边正在滑（[`stripes`]）。
    reach: Option<stripes::Reach>,
    /// 上次排版的各行排在哪（列数、分组定了以后）：条目在第几行、第几列、多高按它算。
    lines: Lines,
    rows: Rows<S>,
    /// 条目是压平的树：每行前面的缩进、小箭头。
    outline: Option<Outline<S>>,
    /// 网格里小箭头放在格子的哪儿（[`List::unfold_corner`]）。
    unfold_corner: Option<(f32, f32)>,
    /// 条目的顺序（[`List::order`]）：应用给的，按格算的；没给就按第几个认条目。
    item_order: Option<Order>,
    order: Option<Order>,
    /// 东西都列在这儿了（[`List::complete`]）。
    complete: bool,
    /// 条目换位置的动画（[`motion`]）。
    motion: Motion,
    course: Course,
    frame: Frame,
    scroller: Scroller,
    /// 下次排版要不要把光标那一项露出来：条目排在哪、有几个，排版时才是新的。
    cursor_due: CursorDue,
    /// 列的是哪一批（[`List::from_top`]）。
    batch: Option<Key>,
    /// 上次排版时条目前面空着多少（物理像素）：上面钉着的列头的高；胶片条放得下时让它在正中的那一截。
    pinned: i32,
    /// 列头和条纹怎么来、怎么走（[`dress`]）；列头滑出来了多少（物理像素），只有它下面那块跟着滚。
    dress: Dress<S>,
    covered: i32,
    /// 现在生成了哪些条目：第一个子控件是选中块，接着是这些条目（各包在一个格子里），再是看得见的
    /// 组名（`titles` 这几组），再是拉的框在看得见的各行上的那一条（`strips` 这几行），最后是钉着的
    /// 几个（[`List::tail`]）。
    items: Range<usize>,
    titles: Range<usize>,
    strips: Range<usize>,
    selection: Selection,
    /// 开着的右键菜单对着的几项，不在选中里的（[`List::menu_on`]）。
    menu_on: Selection,
    on_select: Option<SelectAction<S>>,
    on_settled: Option<SettledAction<S>>,
    on_menu_target: Option<SelectAction<S>>,
    on_activate: Option<ActivateAction<S>>,
    on_shown: Option<ShownAction<S>>,
    report: Report,
    payload: Option<DragPayload<S>>,
    /// 按下以后、松开之前这一下在干什么。
    gesture: Option<Gesture>,
    /// 能拖着换顺序的列表（[`moves`]）：挪完做什么、按住的那一行。
    on_move: Option<MoveAction<S>>,
    /// 文件能放进哪几项（[`drops`]）；拖着停久了打开那一项做什么；停在哪一项上；上次问时停在哪；在边上上次自己滚的时刻。
    drop_into: Option<Rc<DropInto<S>>>,
    drop_rest: Option<RestAction<S>>,
    drop_landing: Option<LandingItem<S>>,
    resting: Option<Resting>,
    drag_point: Option<(f64, f64)>,
    drag_scrolled_at: Option<Instant>,
    moving: Option<Moving>,
    /// 拉着的框（物理像素，在内容里的位置，见 [`List::to_content`]）。
    band: Option<Rect>,
    clicks: Clicks,
    /// 上一下按在哪一项上（`Some(None)` 是空白处）；按着 Ctrl、Shift 的那一下是在多选，不算双击的第一下。
    last_press: Option<Option<usize>>,
    /// 已经只选中它又点了它一下（[`again`]）。
    again: again::Again<S>,
    on_blank_double_click: Option<BlankAction<S>>,
    /// 选中、悬停的底色（会动的果冻块，[`glow`]）。
    glows: Glows,
    /// 指针在哪（物理像素，相对列表左上角）：内容在不动的指针底下滚过去时，悬停那块跟着换条目。上次报给
    /// [`List::on_hover`] 的是哪一项。
    pointer: Option<(f64, f64)>,
    pointed: Option<usize>,
    on_hover: Option<HoverAction<S>>,
    on_middle_press: Option<MiddleAction<S>>,
    /// 描述里说该不该有键盘焦点；现在有没有；焦点来了、走了告诉谁（[`List::on_focus`]）。
    wants_focus: Option<bool>,
    has_focus: bool,
    on_focus: Option<FocusAction<S>>,
    shortcut_keys: Option<ShortcutKeys<S>>,
    /// 上次排版的格宽（物理像素）。
    cell_pixels: f64,
    /// 分组的索引栏（[`rail`]）。
    rail: rail::Rail,
    /// 横着滚过去的能滑到左边多远（逻辑像素，[`List::slides_under`]）；上次排版滑过去了多宽（物理像素）。
    under: f32,
    slid: i32,
}

/// `count` 行、每行 `row_height` 逻辑像素高的列表，第 `index` 行由 `row` 生成。只生成看得见的
/// 那几行。行默认按位置认；条目会插入、删除、换顺序的，用 `.order(…)` 按条目认，换了顺序条目滑到
/// 新位置。底色的规矩和 [`crate::scroll`] 一样。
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
        inert_items: Rc::from([]),
        inert: Rc::from([]),
        unfolded: Rc::from([]),
        weave: Rc::default(),
        bands: Bands::default(),
        unfolding_to: None,
        striped: false,
        reach: None,
        lines: Lines::new(&[], count, 1, f64::from(row_height), 0.0, &[]),
        rows,
        outline: None,
        unfold_corner: None,
        item_order: None,
        order: None,
        complete: false,
        motion: Motion::default(),
        course: Course::Down,
        frame: Frame {
            width: fill(),
            height: fill(),
        },
        scroller: Scroller::new(Axis::Vertical),
        cursor_due: CursorDue::Arriving,
        batch: None,
        pinned: 0,
        dress: Dress::on(),
        covered: 0,
        items: 0..0,
        titles: 0..0,
        strips: 0..0,
        selection: Selection::default(),
        menu_on: Selection::default(),
        on_select: None,
        on_settled: None,
        on_menu_target: None,
        on_activate: None,
        on_shown: None,
        report: Report::default(),
        payload: None,
        gesture: None,
        on_move: None,
        drop_into: None,
        drop_rest: None,
        drop_landing: None,
        resting: None,
        drag_point: None,
        drag_scrolled_at: None,
        moving: None,
        band: None,
        clicks: Clicks::default(),
        last_press: None,
        again: again::Again::Idle,
        on_blank_double_click: None,
        glows: Glows::new(),
        pointer: None,
        pointed: None,
        on_hover: None,
        on_middle_press: None,
        wants_focus: None,
        on_focus: None,
        shortcut_keys: None,
        has_focus: false,
        cell_pixels: 0.0,
        rail: rail::Rail::default(),
        under: 0.0,
        slid: 0,
    }
}

impl<S: 'static> List<S> {
    /// 条目的顺序（会换顺序、插入、删除的列表）：`key_of` 第几个是哪个条目，`position_of` 某个条目排第几。
    /// 两个都只看描述时那份顺序（应用把顺序和它的反查表放进 `Rc` 捕获进来，排序时建一次），不看应用状态：
    /// 换了顺序，框架拿旧描述的问原来、新描述的问现在，看得见的条目滑到新位置，滚进来的从它原来那一边
    /// 进来，滚出去的往它新位置那一边出去。
    pub fn order<K: Hash + 'static>(
        mut self,
        key_of: impl Fn(usize) -> K + 'static,
        position_of: impl Fn(&K) -> Option<usize> + 'static,
    ) -> Self {
        self.item_order = Some(Order::new(key_of, position_of));
        self.order = self.item_order.clone();
        self
    }

    /// 左边 `width` 宽（逻辑像素）的地方浮着一块面板（[`crate::Split::floating`]）：横着滚过去的从它底下滑过去，不在
    /// 这里切断。
    pub fn slides_under(mut self, width: f32) -> Self {
        self.under = width;
        self
    }

    /// 选中了哪些：底下垫强调色的淡底。只选一个时那块淡底换选中时滑过去；焦点换了滚到看得见。
    pub fn selection(mut self, selection: Selection) -> Self {
        self.selection = selection;
        self
    }

    /// 双击、回车打开第几个。
    pub fn on_activate(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.on_activate = Some(Rc::new(action));
        self
    }

    /// 按住选中的拖开时拖走什么（选中的那些文件），应用这时记下自己拖着什么。
    pub fn drag(mut self, payload: impl Fn(&mut S, &Selection) -> Transfer + 'static) -> Self {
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

    /// 拖列头换了先后时做什么：第 `from` 列挪到了第 `to` 个位置（`to` 是挪好以后的序号）。应用在这里改顺序。
    pub fn on_reorder(mut self, action: impl Fn(&mut S, usize, usize) + 'static) -> Self {
        self.details_mut().on_reorder = Some(Rc::new(action));
        self
    }

    /// 在列头上按右键弹出的菜单（哪几列显示）：`items` 在打开时才调。列头上的右键不再落到列表外面包着的菜单上。
    pub fn header_menu(mut self, items: impl Fn(&S) -> Vec<MenuItem<S>> + 'static) -> Self {
        self.details_mut().menu = Some(Rc::new(items));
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

    /// 拖完松开时做什么：各列最后多宽。要写设置的在这里写，拖的半路不写。
    pub fn on_resized(mut self, action: impl Fn(&mut S, &[f32]) + 'static) -> Self {
        self.details_mut().on_resized = Some(Rc::new(action));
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
    /// 让出缩进，能展开的画个小箭头；详细列表里缩进和箭头在 [`Column::branches`] 那一列。点箭头、在焦点上按 → ←（收着的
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

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.frame.height = height.into();
        self
    }
}

impl<S: 'static> Widget<S> for List<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let mut incoming: List<S> = newer(newer_widget);
        assert_eq!(
            self.course, incoming.course,
            "胶片条和往下排的不是同一个列表：给它们不同的 key"
        );
        incoming.weave(self.lines.columns());
        let sizing = (self.count, self.row_height, self.frame, &self.groups);
        let incoming_sizing = (
            incoming.count,
            incoming.row_height,
            incoming.frame,
            &incoming.groups,
        );
        let mut change = Change::layout_if(&sizing, &incoming_sizing)
            | Change::layout_if(&self.rail.labels, &incoming.rail.labels)
            | Change::layout_if(&self.under, &incoming.under)
            | Change::layout_if(&self.complete, &incoming.complete);
        self.under = incoming.under;
        self.complete = incoming.complete;
        // 描述里换了显示方式：条目从原来的地方走过去（只是宽度变了不算，见 [`motion`]）。
        let style = (
            self.cell_width,
            self.row_height,
            &self.groups,
            self.table().is_some(),
        );
        let incoming_style = (
            incoming.cell_width,
            incoming.row_height,
            &incoming.groups,
            incoming.table().is_some(),
        );
        if style != incoming_style {
            self.motion.restyle();
        }
        // 换了一种看法（网格、列表、详细列表）：选中的那一项原来滚在外面也露出来。
        if (self.cell_width.is_some(), self.table().is_some())
            != (incoming.cell_width.is_some(), incoming.table().is_some())
        {
            self.cursor_due = CursorDue::Arriving;
        }
        if self.selection != incoming.selection {
            let carried = self.carries_selection(&incoming);
            // 焦点换了（方向键、应用自己选的）滚到看得见；拉框时焦点不跟着指针，不会和自动滚打架。展开、收起了文件夹，
            // 同一项只是换了格的不算。
            let unfolds = self.unfolded != incoming.unfolded;
            let moved = incoming.selection.cursor() != self.selection.cursor();
            if moved && !(unfolds && carried) && self.cursor_due == CursorDue::Shown {
                self.cursor_due = CursorDue::Moved;
            }
            match carried {
                true => self.glows.carry(&self.selection, &incoming.selection),
                false => self
                    .glows
                    .selection_changed(&self.selection, &incoming.selection),
            }
            self.selection = incoming.selection;
            self.again = again::Again::Idle;
            change |= Change::ANIMATE | Change::LAYOUT;
        }
        if self.batch != incoming.batch {
            self.batch = incoming.batch;
            self.scroller.hold(0.0);
            if self.cursor_due == CursorDue::Moved {
                self.cursor_due = CursorDue::Shown;
            }
            change |= Change::LAYOUT;
        }
        change |= Change::layout_if(&self.cell_width, &incoming.cell_width);
        match (&mut self.rows, incoming.rows) {
            (Rows::Table(table), Rows::Table(incoming)) => {
                let columns = table.merge(*incoming);
                change |= columns;
                // 条纹和各列加起来一样宽。
                if self.striped && columns != Change::NONE {
                    change |= Change::PAINT;
                }
            }
            (Rows::Items(build), Rows::Items(incoming)) => *build = incoming,
            (_, incoming) => {
                change |= Change::LAYOUT;
                let stripes = self.stripes();
                match std::mem::replace(&mut self.rows, incoming) {
                    Rows::Table(table) => self.dress.take_off(table, stripes),
                    Rows::Items(_) => self.dress.put_on(),
                }
            }
        }
        match incoming.wants_focus {
            Some(true) if !self.has_focus => change |= Change::FOCUS,
            Some(false) if self.has_focus => change |= Change::BLUR,
            _ => {}
        }
        self.wants_focus = incoming.wants_focus;
        self.on_focus = incoming.on_focus;
        self.shortcut_keys = incoming.shortcut_keys;
        if self.striped != incoming.striped
            || self.unfolded != incoming.unfolded
            || (self.striped || !self.unfolded.is_empty())
                && (self.row_height != incoming.row_height
                    || self.count != incoming.count
                    || self.groups != incoming.groups)
        {
            change |= Change::PAINT;
        }
        self.striped = incoming.striped;
        self.outline = incoming.outline;
        self.unfold_corner = incoming.unfold_corner;
        self.unfolded = incoming.unfolded;
        self.weave = incoming.weave;
        if self.menu_on != incoming.menu_on {
            self.menu_on = incoming.menu_on;
            change |= Change::PAINT;
        }
        self.groups = incoming.groups;
        self.rail.labels = incoming.rail.labels;
        self.inert_items = incoming.inert_items;
        self.inert = incoming.inert;
        self.count = incoming.count;
        self.row_height = incoming.row_height;
        self.cell_width = incoming.cell_width;
        self.item_order = incoming.item_order;
        self.order = incoming.order;
        self.frame = incoming.frame;
        self.on_select = incoming.on_select;
        self.on_settled = incoming.on_settled;
        self.on_menu_target = incoming.on_menu_target;
        self.on_blank_double_click = incoming.on_blank_double_click;
        self.on_activate = incoming.on_activate;
        self.on_shown = incoming.on_shown;
        self.on_hover = incoming.on_hover;
        self.on_middle_press = incoming.on_middle_press;
        self.payload = incoming.payload;
        self.on_move = incoming.on_move;
        self.drop_into = incoming.drop_into;
        self.drop_rest = incoming.drop_rest;
        self.drop_landing = incoming.drop_landing;
        change
    }

    /// 应用状态变了：看得见的条目都重新生成，按 key 对上原来的，只动变了的。
    fn children(&mut self, app: &S) -> Children<S> {
        let fold = self.fold(app);
        self.items = self.items.start.min(self.count)..self.items.end.min(self.count);
        let mut children = vec![self.backdrop()];
        children.extend(self.items.clone().map(|index| self.row(app, index)));
        self.titles =
            self.titles.start.min(self.groups.len())..self.titles.end.min(self.groups.len());
        children.extend(self.titles.clone().map(|group| self.title(group)));
        // 松开时框已经收掉、还没重排：那几条也不要了。
        if self.band.is_none() {
            self.strips = 0..0;
        }
        children.extend(self.strips.clone().map(|line| self.strip(line)));
        // 换了顺序、看得见的位置上没有了的条目先留着往外走（同一个键对上原来的节点）。
        self.motion.leaving =
            self.motion
                .leavers(&self.items, self.order.as_ref(), self.count, fold);
        children.extend(self.motion.leaving.iter().map(|(key, seat)| match seat {
            Seat::At(index) => self.row(app, *index),
            Seat::Gone => cell::gone_cell(*key),
        }));
        children.extend(self.headed_table().map(Table::header));
        children.push(self.scroller.thumb_element());
        if let Some(table) = self.table() {
            children.push(table.across.thumb_element());
        }
        if self.rail.shown() {
            children.push(self.rail_element(None));
        }
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let was_centred = self.centred_on_cursor();
        let scale = cx.scale();
        let row = f64::from(self.row_height * scale);
        let gutter = (GUTTER * scale).round();
        let constraints = self.course.turn_constraints(constraints);
        let frame = self.course.turn_frame(self.frame);
        let view_width = (constraints.inside(frame, scale).max.width - gutter).max(0.0);
        // 详细列表：上面让出列头；各列加起来比看得见的宽就按各列加起来排，横着滚。
        let header_height = (HEADER_HEIGHT * scale).round();
        let (header_room, columns_width) = match self.table() {
            Some(table) => (header_height, natural_width(&table.columns, scale) as f32),
            None => (0.0, 0.0),
        };
        self.drop_shed_header(cx);
        let width = view_width.max(columns_width);
        let columns = match self.cell_width {
            Some(cell) => ((width / (cell * scale)).floor() as usize).max(1),
            None => 1,
        };
        let sizes: Vec<usize> = self.groups.iter().map(|(_, count)| *count).collect();
        let title_height = if sizes.is_empty() { 0.0 } else { TITLE_HEIGHT };
        let stripes_end = self.stripes_end();
        let rewoven = self.reweave(columns);
        self.lines = Lines::new(
            &sizes,
            self.count,
            columns,
            f64::from(self.row_height),
            f64::from(title_height),
            self.weave.strands(),
        );
        let cell = f64::from(width) / columns as f64;
        let content = self.lines.height();
        let content_px = (content * f64::from(scale)) as f32;
        let natural = Extent::new(constraints.max.width, content_px + header_room);
        let own = constraints.fit(frame, natural, scale);
        let pinned = header_room + self.course.lead(content_px, own.height);
        let mut next = Arrangement {
            order: self.order.clone(),
            lines: self.lines.clone(),
            count: self.count,
            complete: self.complete,
            cell,
            row,
            unit: f64::from(scale),
            view: (0.0, 0.0),
            top: f64::from(pinned),
        };
        let fold = self.fold(cx.app());
        let rearrangement = match cx.is_restyling() {
            true => Rearrangement::Arrived,
            false => self
                .motion
                .rearranged(&next, &self.items, fold, rewoven.is_some()),
        };
        if rearrangement == Rearrangement::Arrived {
            self.dress.put_on();
        }
        // 换了显示方式：光标那一项（看得见的话）或最上面那一项留在屏幕上原来的高度。
        if rearrangement == Rearrangement::Restyled {
            if let Some((index, from_top)) = self.motion.anchor(self.selection.cursor(), &next) {
                let top = next.rect(index).y;
                self.scroller
                    .hold((f64::from(top) - from_top) / f64::from(scale));
            }
        }
        // 横着的滚动条压在最下面一条上：竖着多滚这么一点，最后一行能滚到它上面。
        let below = if columns_width > view_width {
            gutter
        } else {
            0.0
        };
        let visible = (own.height - pinned).max(0.0);
        let viewport = f64::from((visible - below) / scale);
        self.scroller.arrange(content, viewport, scale);
        // 胶片条变宽变窄、多了少了：原来在正中的还在正中。
        if was_centred && !self.centred_on_cursor() && self.cursor_due == CursorDue::Shown {
            self.cursor_due = CursorDue::Arriving;
        }
        if self.show_due_cursor(viewport) {
            cx.animate();
        }
        let offset = self.scroller.arrange(content, viewport, scale) as f64;
        let across = match &mut self.rows {
            Rows::Table(table) => table.across.arrange(
                f64::from(columns_width / scale),
                f64::from(view_width / scale),
                scale,
            ),
            Rows::Items(_) => 0,
        };
        let scrolled_across = match self.course {
            Course::Down => across as f32,
            Course::Across => offset as f32,
        };
        self.slid = scrolled_across.min((self.under * scale).round()) as i32;
        if let Rearrangement::Folded(fold) = rearrangement {
            self.show_unfolded(fold, f64::from(visible));
        } else if self.motion.is_settled() {
            self.unfolding_to = None;
        }
        self.pinned = pinned as i32;
        let origin = (-(across as f64), f64::from(pinned) - offset);
        let unit = f64::from(scale);
        let shown_to = (offset + f64::from(visible)).max(self.unfolding_to.unwrap_or(0.0));
        // 胶片条滑到旁边面板底下的那几张也还画着。
        let shown_from = match self.course {
            Course::Down => offset,
            Course::Across => offset - f64::from(self.slid),
        };
        let lines = self.lines.lines_between(shown_from / unit, shown_to / unit);
        let range = self.lines.items_in(&lines);
        let titles = self.lines.titles_in(&lines);
        let strips = self.band_rows(lines);
        let arrived = self
            .motion
            .leaving
            .iter()
            .any(|(key, _)| !self.motion.in_flight(*key));
        if range != self.items
            || titles != self.titles
            || strips != self.strips
            || rearrangement != Rearrangement::Unchanged
            || arrived
            || rewoven.is_some()
        {
            let children = cx.children();
            let drawn = self.drawn_cells(&children, rewoven.as_deref());
            let leaving = match rearrangement {
                Rearrangement::Unchanged => self.still_leaving(&children),
                _ => self.leaving_after_rearrange(&children, &drawn, &range),
            };
            self.materialize(cx, &drawn, range, titles, strips, leaving);
        }
        next.view = (offset, shown_to);
        let children = cx.children();
        let titles_at = 1 + self.items.len();
        let strips = titles_at + self.titles.len();
        let tail = children.len() - self.tail();
        let leavers_at = tail - self.motion.leaving.len();
        let shift = self.motion.shift(&next);
        if rearrangement != Rearrangement::Unchanged {
            let drawn: Vec<(Key, Seat)> = self
                .items
                .clone()
                .map(|index| (key_at(self.order.as_ref(), index), Seat::At(index)))
                .chain(self.motion.leaving.iter().copied())
                .collect();
            match rearrangement {
                Rearrangement::Folded(fold) => self.motion.start_fold(&next, &drawn, fold),
                Rearrangement::Reordered | Rearrangement::Restyled => {
                    self.motion.start(&next, &drawn);
                }
                Rearrangement::Arrived | Rearrangement::Unchanged => {}
            }
        }
        self.extend_stripes(stripes_end, next.view.1 / unit, rearrangement);
        let pull = (self.motion.drawer(), shift);
        self.bands.arrange(&next, rearrangement, pull);
        if self.reach.is_some() || !self.dress.is_settled() || !self.bands.is_settled() {
            cx.animate();
        }
        // 换了显示方式：条目里标了 `morph` 的从原来的样子变过来。
        cx.restyling(rearrangement == Rearrangement::Restyled, |cx| {
            self.place_items(
                cx,
                &children[1..titles_at],
                &children[leavers_at..tail],
                &next,
                origin,
            );
        });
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
        self.sync_glows(rearrangement);
        self.ride_glows();
        // 内容在不动的指针底下滚过去了：悬停那块换到现在指针下面的条目。
        if let Some((x, y)) = self.pointer {
            let under = (y >= f64::from(pinned))
                .then(|| self.item_under((x - origin.0, y - origin.1)))
                .flatten();
            self.hover_lands_on(under);
        }
        self.place_glows(cx, children[0], origin);
        if !self.glows.is_settled() {
            cx.animate();
        }
        self.place_strips(cx, &children[strips..leavers_at], origin);
        let mut tail = children[tail..].iter();
        self.covered = 0;
        if let Some(table) = self.headed_table() {
            let header = *tail.next().expect("有列头就有它的节点");
            let width = view_width.max(natural_width(&table.columns, scale) as f32);
            let across = table.across.pixel_offset() as f32;
            let covered = (header_height * self.dress.shown() as f32).round();
            cx.measure(header, Constraints::tight(width, header_height));
            cx.place(header, -across, covered - header_height);
            cx.inert(header, self.table().is_none());
            self.covered = covered as i32;
        }
        let (right, bottom) = (own.width.round() as i32, own.height.round() as i32);
        let gutter = gutter as i32;
        let thumb = *tail.next().expect("一直有竖着的滑块");
        let vertical = Rect::from_edges(right - gutter, self.pinned, right, bottom - below as i32);
        let along = self.course.turn_rect(vertical);
        self.scroller.place_thumb(cx, thumb, along);
        if let Rows::Table(table) = &mut self.rows {
            let thumb = *tail.next().expect("详细列表有横着的滑块");
            // 横着放得下就没有这一条，最后一行一直排到底边。
            let horizontal = Rect::from_edges(0, bottom - below as i32, right - gutter, bottom);
            table.across.place_thumb(cx, thumb, horizontal);
        }
        if self.rail.shown() {
            let rail = *children.last().expect("有栏就有它的节点");
            self.place_rail(cx, rail, offset, own, pinned, gutter as f32);
        }
        self.course.turn_extent(own)
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let area = self.clip_area(cx.bounds);
        cx.lay_ground(painter);
        self.paint_stripes(painter, cx);
        self.paint_bands(painter, cx);
        cx.restore_glow(painter, area);
        self.paint_gap(painter, cx);
        self.paint_menu_ring(painter, cx);
    }

    fn clip_area(&self, bounds: Rect) -> Rect {
        slid_out(bounds, self.slid)
    }

    fn overflow(&self) -> Overflow {
        Overflow::Scroll
    }

    fn flight_area(&self, lane: Rect, area: Rect) -> Rect {
        let [lane, area] = [lane, area].map(|rect| self.course.turn_rect(rect));
        let open = Rect::from_edges(area.x, lane.y, area.right(), lane.bottom());
        self.course.turn_rect(open)
    }

    fn pattern_origin(&self) -> Option<(i32, i32)> {
        self.stripes_origin()
    }

    fn scroll_area(&self, bounds: Rect) -> Rect {
        let whole = self.clip_area(bounds);
        let area = Rect::from_edges(
            whole.x,
            whole.y + self.covered,
            whole.right(),
            whole.bottom(),
        );
        let area = self.scroller.beside_gutter(area, bounds);
        match &self.rows {
            Rows::Table(table) => table.across.beside_gutter(area, bounds),
            Rows::Items(_) => area,
        }
    }

    fn wants_focus(&self) -> bool {
        self.wants_focus == Some(true)
    }

    fn focusable(&self) -> bool {
        self.on_select.is_some()
    }

    fn pointer_shape(&self) -> PointerShape {
        self.item_pointer()
    }

    /// 一项一个节点（格子，[`Entry`]）；有焦点时读屏软件的焦点在光标那一项上。
    fn accessibility(&self, cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        let mut node = accesskit::Node::new(accesskit::Role::ListBox);
        node.set_size_of_set(self.count);
        if self.on_select.is_some() {
            node.set_multiselectable();
        }
        if let Some(cursor) = self
            .selection
            .cursor()
            .filter(|cursor| self.items.contains(cursor))
        {
            node.set_active_descendant(cx.child(1 + cursor - self.items.start));
        }
        Some(node)
    }

    fn menu_anchor(&self, bounds: Rect, scale: f32) -> Option<(f64, f64)> {
        self.cursor_anchor(bounds, scale)
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        self.again_event(event, cx);
        // 读屏软件按了一项（第几个子控件是哪一项见 [`List::items`]）：只选它。
        if let Event::Activate(Pressed::Child(child)) = *event {
            let item = child
                .checked_sub(1)
                .filter(|offset| *offset < self.items.len())
                .map(|offset| self.items.start + offset);
            return match (item, &self.on_select) {
                (Some(item), Some(_)) => {
                    self.select(cx, Selection::only(item));
                    Status::Handled
                }
                _ => Status::Ignored,
            };
        }
        if *event == Event::Wake {
            self.report_shown(cx);
        }
        if self.rail_event(event, cx) == Status::Handled {
            return Status::Handled;
        }
        if self.first_look(event, cx) == Status::Handled {
            return Status::Handled;
        }
        let step = ROWS_PER_STEP * f64::from(self.row_height);
        let scrolled = match self.course {
            Course::Down => self.scroller.event(event, cx, step),
            Course::Across => self.scroller.event_either_way(event, cx, step),
        };
        if scrolled == Status::Handled {
            return Status::Handled;
        }
        if let Rows::Table(table) = &mut self.rows {
            if table.across.event(event, cx, step) == Status::Handled {
                return Status::Handled;
            }
        }
        if self.drop_event(event, cx) == Status::Handled {
            return Status::Handled;
        }
        match self.on_move {
            Some(_) => self.move_event(event, cx),
            None => self.select_event(event, cx),
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let mut scrolled = self.scroller.animate(seconds);
        if let Rows::Table(table) = &mut self.rows {
            let across = table.across.animate(seconds);
            scrolled.change |= across.change;
            scrolled.running |= across.running;
        }
        self.glows.step(seconds);
        let travelling = !self.motion.is_settled();
        self.motion.step(seconds);
        // 底色、换位置的条目都在排版时摆：走到了新的样子才要重排。
        let moved = self.glows.moved(self.glow_unit()) || travelling;
        let mut change = scrolled.change;
        if self.step_stripes(seconds) {
            change |= Change::PAINT;
        }
        // 列头一路露出来、盖上的那一条不跟着滚：整块重画，不挪像素。
        if self.dress.step(seconds) {
            change |= Change::LAYOUT | Change::PAINT;
        }
        if self.bands.step(seconds) {
            change |= Change::LAYOUT | Change::PAINT;
        }
        if moved {
            change |= Change::LAYOUT;
        }
        let report = self.step_report(seconds);
        Animation {
            change,
            running: scrolled.running
                || !self.glows.is_settled()
                || !self.motion.is_settled()
                || !self.dress.is_settled()
                || !self.bands.is_settled()
                || self.reach.is_some()
                || report.running,
            wake: report.wake,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic List);
