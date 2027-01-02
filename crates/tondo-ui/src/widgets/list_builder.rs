//! 造列表、网格、详细列表，和应用给它们设的东西。

use std::hash::Hash;
use std::rc::Rc;

use tondo::Transfer;

use crate::element::{hash_key, Element};
use crate::selection::Selection;
use crate::units::{fill, Axis, Frame, Length};
use crate::widgets::menu_item::MenuItem;
use crate::widgets::press::Clicks;
use crate::widgets::scroller::Scroller;

use super::band::Bands;
use super::cell::Fit;
use super::columns::{Column, SortOrder};
use super::course::{Course, Look};
use super::dress::Dress;
use super::glow::{Glows, TILE_GAP};
use super::header::Table;
use super::lines::{Heading, Lines};
use super::motion::{Motion, Order};
use super::outline::{Branch, Outline, ShapeFn, ToggleAction};
use super::select::MenuRing;
use super::shown::Report;
use super::{again, rail, CursorDue, List, Rows};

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

/// 平铺：同 [`grid`]，每格里的东西撑满这一格，四面空出一圈。
pub fn tiles<S: 'static>(
    count: usize,
    cell: (f32, f32),
    item: impl Fn(&S, usize) -> Element<S> + 'static,
) -> List<S> {
    List {
        fit: Fit::Spaced(TILE_GAP.0, TILE_GAP.1),
        ..grid(count, cell, item)
    }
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

pub(super) fn collection<S: 'static>(
    count: usize,
    row_height: f32,
    cell_width: Option<f32>,
    rows: Rows<S>,
) -> List<S> {
    List {
        count,
        row_height,
        cell_width,
        fit: match cell_width {
            Some(_) => Fit::Center,
            None => Fit::Fill,
        },
        groups: Rc::from([]),
        inert_items: Rc::from([]),
        inert: Rc::from([]),
        unfolded: Rc::from([]),
        weave: Rc::default(),
        bands: Bands::default(),
        unfolding_to: None,
        striped: false,
        reach: None,
        lines: Lines::new(
            &[],
            count,
            1,
            f64::from(row_height),
            Heading::Line(0.0),
            &[],
        ),
        rows,
        outline: None,
        unfold_corner: None,
        item_order: None,
        order: None,
        complete: false,
        motion: Motion::default(),
        course: Course::Down,
        look: None,
        frame: Frame {
            width: fill(),
            height: fill(),
        },
        scroller: Scroller::new(Axis::Vertical),
        cursor_due: CursorDue::Arriving,
        batch: None,
        place: Default::default(),
        pinned: 0,
        head: 0,
        dress: Dress::on(),
        covered: 0,
        items: 0..0,
        titles: 0..0,
        strips: 0..0,
        selection: Selection::default(),
        menu_ring: MenuRing::around(Selection::default()),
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
        rail: rail::Rail::none(),
        says: None,
        covered_below: 0.0,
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

    /// 条目画成哪种样子：排法一样（都是网格）、画的不一样的几种看法靠它分开，换了就照换看法来，只有新样子才有的淡进来。
    pub fn look(mut self, look: impl Hash) -> Self {
        self.look = Some(hash_key(&look));
        self
    }

    /// 现在是哪种看法：往哪排，网格、列表还是详细列表，再加应用说的。
    pub(super) fn look_shown(&self) -> Look {
        Look {
            course: self.course,
            grid: self.cell_width.is_some(),
            table: self.table().is_some(),
            named: self.look,
        }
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

    pub(super) fn table(&self) -> Option<&Table<S>> {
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
        self.outline = Some(Outline {
            shape,
            arrow_tag: None,
            on_toggle,
        });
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
