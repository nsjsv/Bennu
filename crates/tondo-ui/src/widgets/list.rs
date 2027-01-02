//! 列表和网格：几十万个条目也只生成看得见的那几行；滚动时挪像素，只画新露出来的行。网格是每行
//! 放好几格的列表，列数按宽度定；照片墙一行放几项按各项的长宽比定（[`shelves`]）；详细列表是每行分几列、上面钉着列头的列表（[`header`]）。选中由
//! 应用存着，点、框选、方向键怎么选由列表管（[`select`]）。

use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use tondo::{accesskit, Painter, PointerShape, Rect};

pub use columns::{Column, SortOrder};
pub use course::{columnar, filmstrip};
pub use outline::{Branch, Fold};
pub use place::ListPlace;
pub use select::Settled;
pub use shelves::wall;
pub use shown::ScrollMotion;
pub use weave::Unfolded;

use super::press::Clicks;
use super::scroller::{slid_out, Scroller, GUTTER};
use crate::element::{Element, Key};
use crate::selection::Selection;
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, PaintCx,
    Pressed, Status, Widget,
};
use band::Bands;
use builder::collection;
pub use builder::{details, grid, list};
use columns::natural_width;
use course::{Course, Look, GROUP_GAP};
use dress::Dress;
use drops::{DropInto, LandingItem, RestAction, Resting};
use glow::Glows;
use header::{Table, HEADER_HEIGHT};
use hover::{HoverAction, MiddleAction};
use keys::{FocusAction, ShortcutKeys};
use lines::{Heading, Lines};
use motion::{key_at, Arrangement, Motion, Order, Rearrangement, Seat};
use moves::{MoveAction, Moving};
use outline::Outline;
use select::{ActivateAction, BlankAction, DragPayload, Gesture, SelectAction, SettledAction};
use shelves::Shapes;
use shown::{Report, ShownAction};
use weave::Weave;

#[path = "list_again.rs"]
mod again;
#[path = "list_band.rs"]
mod band;
#[path = "list_builder.rs"]
mod builder;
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
pub(crate) mod outline;
#[path = "list_place.rs"]
mod place;
#[path = "list_rail.rs"]
mod rail;
#[path = "list_select.rs"]
mod select;
#[path = "list_shelves.rs"]
mod shelves;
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
/// 照片墙的一行有好几行字那么高。
const WALL_ROWS_PER_STEP: f64 = 1.0;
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
    /// 照片墙各项的长宽比；别的没有。
    shapes: Option<Shapes>,
    fit: cell::Fit,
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
    unfold_corner: Option<outline::Corner>,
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
    place: place::Place,
    /// 上次排版时条目前面空着多少（物理像素）：上面钉着的列头的高；胶片条放得下时让它在正中的那一截。
    pinned: i32,
    /// 上次排版时条目横着让出多少（物理像素）：一列列的分了组，顶上写组名的那一截。
    head: i32,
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
    menu_ring: select::MenuRing,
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
    /// 分组的索引栏（[`rail`]）；拖着滚动条时旁边写什么。
    rail: rail::Rail,
    says: Option<rail::SaysAt<S>>,
    /// 底下多高被别的东西盖着（逻辑像素，[`List::covered_below`]）。
    covered_below: f32,
    /// 横着滚过去的能滑到左边多远（逻辑像素，[`List::slides_under`]）；上次排版滑过去了多宽（物理像素）。
    under: f32,
    slid: i32,
}

impl<S: 'static> Widget<S> for List<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let mut incoming: List<S> = newer(newer_widget);
        assert_eq!(
            self.course, incoming.course,
            "横着排的和往下排的不是同一个列表：给它们不同的 key"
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
            | self.rail.merge(&incoming.rail)
            | Change::layout_if(&self.under, &incoming.under)
            | Change::layout_if(&self.complete, &incoming.complete);
        self.under = incoming.under;
        self.complete = incoming.complete;
        // 描述里换了显示方式：条目从原来的地方走过去（只是宽度变了不算，见 [`motion`]）。
        let looks_new = self.look_shown() != incoming.look_shown();
        let style = (self.cell_width, self.row_height, &self.groups);
        let incoming_style = (incoming.cell_width, incoming.row_height, &incoming.groups);
        if looks_new || style != incoming_style {
            self.motion.restyle();
        }
        if !same_shapes(self.shapes.as_ref(), incoming.shapes.as_ref()) {
            self.motion.reshape();
            change |= Change::LAYOUT;
        }
        self.shapes = incoming.shapes.take();
        // 换了一种看法（网格、列表、详细列表）：选中的那一项原来滚在外面也露出来。
        if looks_new {
            self.cursor_due = CursorDue::Arriving;
            // 看得见的还是那几项，应用要读的却不一样了（大一档的缩略图、大小和时间）：再报一次。
            self.report = Report::default();
            change |= Change::ANIMATE;
        }
        let (from, to) = (self.cursor_key(), incoming.cursor_key());
        let replaced = from.is_some() && to.is_some() && from != to;
        // 看着的那一项没了，后面的补到了它那一格（删掉）：中间隔着组名时，补上来的在看得见的底边下面。
        let cursor = self.selection.cursor();
        let in_sight = cursor.is_some_and(|cursor| self.items.contains(&cursor));
        if replaced && in_sight && self.cursor_due == CursorDue::Shown {
            self.cursor_due = CursorDue::Moved;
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
            if replaced {
                self.settle_here();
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
        change |= self.follow_place(incoming.place);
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
        change |= self.menu_ring.merge(incoming.menu_ring);
        self.groups = incoming.groups;
        self.says = incoming.says;
        self.covered_below = incoming.covered_below;
        self.inert_items = incoming.inert_items;
        self.inert = incoming.inert;
        self.count = incoming.count;
        self.row_height = incoming.row_height;
        self.cell_width = incoming.cell_width;
        self.fit = incoming.fit;
        self.item_order = incoming.item_order;
        self.order = incoming.order;
        self.frame = incoming.frame;
        self.keep_shelved();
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
        if self.rail.drawn() {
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
        self.drop_shed_header(cx);
        self.drop_gone_rail(cx);
        // 详细列表：上面让出列头；各列加起来比看得见的宽就按各列加起来排，横着滚。
        let header_height = (HEADER_HEIGHT * scale).round();
        let (header_room, columns_width) = match self.table() {
            Some(table) => (header_height, natural_width(&table.columns, scale) as f32),
            None => (0.0, 0.0),
        };
        let taken = gutter + self.rail_room(cx, constraints.max, gutter + columns_width);
        let view_width = (constraints.inside(frame, scale).max.width - taken).max(0.0);
        let (heading, head) = match self.course {
            Course::Down | Course::Film => (Heading::Line(f64::from(self.title_height())), 0.0),
            Course::Columns => (
                Heading::Beside(GROUP_GAP),
                (self.title_height() * scale).round(),
            ),
        };
        self.head = head as i32;
        let width = (view_width.max(columns_width) - head).max(0.0);
        let columns = match self.cell_width {
            Some(cell) => ((width / (cell * scale)).floor() as usize).max(1),
            None => 1,
        };
        let stripes_before = self.stripes();
        let rewoven = self.reweave(columns);
        self.lines = match &self.shapes {
            None => self.even_lines(columns, heading),
            Some(shapes) => self.shelved_lines(shapes, f64::from(width.floor()), scale.into()),
        };
        let cell = match (self.course, self.cell_width, &self.shapes) {
            // 照片墙各项的左右边本来就是物理像素。
            (_, _, Some(_)) => 1.0,
            // 每项的高不跟着窗口伸缩，余下的空在底下。
            (Course::Columns, Some(cell), None) => f64::from((cell * scale).round()),
            _ => f64::from(width) / columns as f64,
        };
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
            beside: f64::from(head),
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
        let visible = (own.height - pinned).max(0.0);
        // 换了显示方式：光标那一项（看得见的话）或最上面那一项留在屏幕上原来的高度。原来停在顶上、那一项在头一屏里的还在顶上：
        // 刚出来的第一个组名不顶到外面去。
        if rearrangement == Rearrangement::Restyled {
            if let Some(anchor) = self.motion.anchor(self.selection.cursor(), &next) {
                let item = next.rect(anchor.index);
                let stays = self.motion.was_at_start() && item.bottom() as f32 <= visible;
                let moved = (f64::from(item.y) - anchor.was_at) / f64::from(scale);
                match (stays, self.motion.only_reshaped()) {
                    (true, true) => {}
                    // 照片多大是滚着的时候一批批知道的：正滚着的接着滚。
                    (false, true) => self.scroller.follow(moved),
                    (true, false) => self.scroller.hold(0.0),
                    (false, false) => self
                        .scroller
                        .hold(moved + anchor.seen_from / f64::from(scale)),
                }
            }
        }
        // 横着的滚动条压在最下面一条上：竖着多滚这么一点，最后一行能滚到它上面。
        let below = if columns_width > view_width {
            gutter
        } else {
            0.0
        };
        let viewport = f64::from((visible - below) / scale);
        self.resume_place();
        self.scroller.arrange(content, viewport, scale);
        // 胶片条变宽变窄、多了少了：原来在正中的还在正中。
        if was_centred && !self.centred_on_cursor() && self.cursor_due == CursorDue::Shown {
            self.cursor_due = CursorDue::Arriving;
        }
        // 换了顺序，光标那一项去了很远：直接到位，各行从屏幕上原来的地方滑过去。边滚边换的话，原来看得见的刚当成走了的淡掉，
        // 又滚了回来。
        if rearrangement == Rearrangement::Reordered && self.cursor_due == CursorDue::Moved {
            self.cursor_due = CursorDue::Arriving;
        }
        if self.show_due_cursor(viewport) {
            cx.animate();
        }
        let offset = self.scroller.arrange(content, viewport, scale) as f64;
        self.keep_place();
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
            Course::Film | Course::Columns => offset as f32,
        };
        self.slid = scrolled_across.min((self.under * scale).round()) as i32;
        if let Rearrangement::Folded(fold) = rearrangement {
            self.show_unfolded(fold, f64::from(visible));
        } else if self.motion.is_settled() {
            self.unfolding_to = None;
        }
        self.pinned = pinned as i32;
        let origin = (f64::from(head) - across as f64, f64::from(pinned) - offset);
        let unit = f64::from(scale);
        let shown_to = (offset + f64::from(visible)).max(self.unfolding_to.unwrap_or(0.0));
        // 横着排的滑到旁边面板底下的那几项也还画着。
        let shown_from = match self.course {
            Course::Down => offset,
            Course::Film | Course::Columns => offset - f64::from(self.slid),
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
        self.extend_stripes(stripes_before, next.view.1 / unit, rearrangement);
        let pull = (self.motion.drawer(), shift);
        self.bands.arrange(&next, rearrangement, pull);
        if self.reach.is_some() || !self.dress.is_settled() || !self.bands.is_settled() {
            cx.animate();
        }
        // 换了显示方式：条目里标了 `morph` 的从原来的样子变过来。照片墙上换了先后，落到哪一行就是那一行的大小。
        let resized = self.shapes.is_some() && rearrangement == Rearrangement::Reordered;
        let restyled = resized || rearrangement == Rearrangement::Restyled;
        cx.restyling(restyled, |cx| {
            self.place_items(
                cx,
                &children[1..titles_at],
                &children[leavers_at..tail],
                &next,
                origin,
            );
        });
        self.place_titles(cx, &children[titles_at..strips], width, origin);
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
        self.scroller
            .say(self.says_beside_thumb(cx.app(), origin.1));
        self.scroller.place_thumb(cx, thumb, along);
        if let Rows::Table(table) = &mut self.rows {
            let thumb = *tail.next().expect("详细列表有横着的滑块");
            // 横着放得下就没有这一条，最后一行一直排到底边。
            let horizontal = Rect::from_edges(0, bottom - below as i32, right - gutter, bottom);
            table.across.place_thumb(cx, thumb, horizontal);
        }
        if self.rail.drawn() {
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
        let rows = match &self.shapes {
            None => self.course.rows_per_step(),
            Some(_) => WALL_ROWS_PER_STEP,
        };
        let step = rows * f64::from(self.row_height);
        let scrolled = match self.course {
            Course::Down => self.scroller.event(event, cx, step),
            Course::Film | Course::Columns => self.scroller.event_either_way(event, cx, step),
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
        if self.rail.step(seconds) {
            change |= Change::LAYOUT;
        }
        if self.step_stripes(seconds) | self.menu_ring.step(seconds) {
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
                || !(self.menu_ring.is_settled() && self.rail.is_settled())
                || report.running,
            wake: report.wake,
            ..Animation::IDLE
        }
    }
}

fn same_shapes(a: Option<&Shapes>, b: Option<&Shapes>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

crate::into_element!(generic List);
