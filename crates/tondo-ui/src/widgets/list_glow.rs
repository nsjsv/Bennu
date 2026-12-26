//! 选中和悬停的底色：都是会动的果冻块，垫在条目底下。
//!
//! - 悬停：整个列表只有一块淡色的，指针换了条目就滑过去；从外面进来在那一格淡入，出去原地淡出。内容在不动的
//!   指针底下滚过去时直接到指针下面那一格。
//! - 选中：看得见的每一段选中一块（列表里连着、同一组的几行是一段，网格里一格一段）。只选一个时
//!   换选中整块滑过去；Shift 连选时那一段伸缩；Ctrl 点加上的从原来焦点那块分出来滑过去；去掉的
//!   淡出。全选、拉框这种一下变一大片的就地淡入，不从别处飞过来。滚进来的、滚出去的不算变化。
//!   原来那块滚出去了（不在看得见的条目里）或者离得很远，照样滑：从看得见的那几行外面、它在的那一边进来。
//!
//! 各块是一个零大小的托底（[`Backdrop`]）的子控件：托底不占地方、指针点不到（点中先看父控件的
//! 范围），滚动时也不用重画，只有动了的那几块重画。

use std::ops::Range;

use tondo::{Painter, PointerShape, Rect, Spring, SpringParams};

use super::motion::{key_at, Rearrangement};
use super::List;
use crate::element::{hash_key, Element};
use crate::glow::HOVER_LAYER;
use crate::selection::Selection;
use crate::tree::NodeId;
use crate::units::{Constraints, Extent};
use crate::widget::{newer, Change, Children, LayoutCx, PaintCx, Widget};
use crate::widgets::jelly::{JellySpan, BOUNCE};
use crate::widgets::press::hand;

/// 底色比条目占的地方左右、上下各缩进多少（逻辑像素），挨着的两块中间有缝：列表里只隔开上下两行，网格里四面都隔开，
/// 靠边的一格不伸到就地展开的那层底外面（[`super::band`]）。
const ROW_GAP: (f32, f32) = (0.0, 1.0);
pub(super) const TILE_GAP: (f32, f32) = (4.0, 2.0);
/// 能放进去的那一项的边多粗（逻辑像素）。
const DROP_EDGE: f32 = 1.5;

/// 一块底色画成什么样。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shade {
    /// 选中：强调色的淡底。
    Selected,
    /// 指针停着：主题的状态层。
    Hover,
    /// 拖着文件停在能放进去的那一项上：强调色的淡底围一圈强调色的边。
    Drop,
}
/// Ctrl 点加上的那块从原来那块里分出来：舌头伸出原来那块多远、多粗（行或列，整格是 1）；飞的那
/// 一滴多长、多粗；到了撑开时最多鼓到几倍粗；原来那块被拽的那一头甩出去多快（行或列每秒）。
const REACH: f64 = 0.85;
const TONGUE: f64 = 0.55;
const DROP_LENGTH: f64 = 0.6;
const DROP_GIRTH: f64 = 0.38;
const BULGE: f64 = 1.04;
const TUG: f64 = 18.0;

/// 从别的块分出来的那块这一趟，三段，每段都是弹簧（中途又换了选中，这一趟作废，直接朝新的地方去）：
/// 1. 拽：从原来那块里朝目标伸出一条细一点的舌头，后头还埋在原来那块里；原来那块被拽的那一头也
///    鼓出去再弹回来；
/// 2. 飞：舌头掐断成一滴（矮一截、窄成四成），慢一点滑到目标那一格，看得清；
/// 3. 填：到了撑开，填满那一格，冲过头一点再落回。
struct Trip {
    /// 最后要占的上下边、左右边（按行高、按列）。
    rows: (f64, f64),
    columns: (f64, f64),
    /// 沿哪根轴走（竖着走是真），往大的那边走（往下、往右是真），舌头伸到哪。
    vertical: bool,
    forward: bool,
    reach: f64,
    stage: Stage,
    /// 横过来的粗细是整格的几成。
    girth: Spring,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Pull,
    Fly,
    Fill,
}

/// 一块底色：要占的条目，上下边（按行高算）、左右边（第几列），淡入淡出。
struct Block {
    key: u64,
    items: Range<usize>,
    rows: JellySpan,
    columns: JellySpan,
    shown: Spring,
    /// 从别的块分出来、还在路上。
    trip: Option<Trip>,
    /// 排列变了、选中没变：贴着它的条目走（[`List::ride_glows`]），条目到了才停。
    riding: bool,
}

impl Block {
    fn look(&self, unit: (f64, f64)) -> (Rect, u8) {
        let (mut top, mut bottom) = self.rows.edges();
        let (mut left, mut right) = self.columns.edges();
        if let Some(trip) = &self.trip {
            // 横过来那个方向绕中心缩放：竖着走的变窄、横着走的变矮。
            let girth = trip.girth.value().clamp(0.0, BULGE);
            if trip.vertical {
                let (center, half) = ((left + right) / 2.0, (right - left) / 2.0 * girth);
                (left, right) = (center - half, center + half);
            } else {
                let (center, half) = ((top + bottom) / 2.0, (bottom - top) / 2.0 * girth);
                (top, bottom) = (center - half, center + half);
            }
        }
        let pixel = |value: f64, unit: f64| (value * unit).round() as i32;
        let rect = Rect::from_edges(
            pixel(left, unit.0),
            pixel(top, unit.1),
            pixel(right, unit.0),
            pixel(bottom, unit.1),
        );
        let alpha = (self.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8;
        (rect, alpha)
    }

    /// 要去的地方：在路上的按这一趟最后要占的算。
    fn aimed(&self) -> ((f64, f64), (f64, f64)) {
        match &self.trip {
            Some(trip) => (trip.rows, trip.columns),
            None => (self.rows.target(), self.columns.target()),
        }
    }

    fn step(&mut self, seconds: f64) {
        self.rows.step(seconds);
        self.columns.step(seconds);
        self.shown.step(seconds);
        if let Some(trip) = &mut self.trip {
            trip.girth.step(seconds);
        }
        self.advance_trip();
    }

    /// 这一段走得差不多了就换下一段。
    fn advance_trip(&mut self) {
        let Some(trip) = &mut self.trip else {
            return;
        };
        let (along, across) = match trip.vertical {
            true => (&mut self.rows, &mut self.columns),
            false => (&mut self.columns, &mut self.rows),
        };
        let (along_end, across_end) = match trip.vertical {
            true => (trip.rows, trip.columns),
            false => (trip.columns, trip.rows),
        };
        let middle = |(start, end): (f64, f64)| (start + end) / 2.0;
        match trip.stage {
            Stage::Pull => {
                let (start, end) = along.edges();
                let lead = if trip.forward { end } else { start };
                if (trip.reach - lead).abs() < 0.3 * REACH {
                    trip.stage = Stage::Fly;
                    let center = middle(along_end);
                    along.drift_to(center - DROP_LENGTH / 2.0, center + DROP_LENGTH / 2.0);
                    across.drift_to(across_end.0, across_end.1);
                    trip.girth.set_target(DROP_GIRTH);
                }
            }
            Stage::Fly => {
                let near = (middle(along.edges()) - middle(along_end)).abs() < 0.2
                    && (middle(across.edges()) - middle(across_end)).abs() < 0.2;
                if near {
                    trip.stage = Stage::Fill;
                    along.move_to(along_end.0, along_end.1);
                    trip.girth.retune(BOUNCE);
                    trip.girth.set_target(1.0);
                }
            }
            Stage::Fill => {
                if along.is_settled() && across.is_settled() && trip.girth.is_settled() {
                    self.trip = None;
                }
            }
        }
    }

    /// 一列多宽、一行多高从 `from` 换成了 `to`（物理像素，列表↔网格）：现在的位置按新的单位重算，屏幕上
    /// 还在原地，再从这里走到新的样子。
    fn rescale(&mut self, from: (f64, f64), to: (f64, f64)) {
        let (top, bottom) = self.rows.edges();
        let (left, right) = self.columns.edges();
        let (across, down) = (from.0 / to.0, from.1 / to.1);
        self.rows.jump_to(top * down, bottom * down);
        self.columns.jump_to(left * across, right * across);
    }

    fn is_settled(&self) -> bool {
        self.rows.is_settled()
            && self.columns.is_settled()
            && self.shown.is_settled()
            && self.trip.is_none()
    }
}

/// 列表上的各块底色。
pub(super) struct Glows {
    blocks: Vec<Block>,
    /// 淡出中的选中块（选中里去掉了）：淡完就丢。
    leaving: Vec<Block>,
    hover: Block,
    /// 指针在哪个条目上；那一块画成悬停的样子还是能放进去的样子。
    hovered: Option<usize>,
    hover_shade: Shade,
    next_key: u64,
    /// 选中变了还没对上；Ctrl 点加上一个时，从哪个条目那块分出来。
    changed: Option<Option<usize>>,
    /// 原来的选中是整整一段、现在一个都不选了：换选中时块从它那里滑过来（它滚出去了也知道从哪边来）。
    moved_from: Option<Range<usize>>,
    /// 上次排版摆的样子：动画走到新的样子才重排。
    placed: Vec<(u64, Rect, u8, Shade)>,
    /// 各块的位置是按多宽一列、多高一行记的（物理像素）。
    unit: Option<(f64, f64)>,
}

impl Glows {
    pub(super) fn new() -> Self {
        Self {
            blocks: Vec::new(),
            leaving: Vec::new(),
            hover: Block {
                key: 0,
                items: 0..0,
                rows: JellySpan::new(0.0, 1.0),
                columns: JellySpan::new(0.0, 1.0),
                shown: Spring::new(0.0, SpringParams::FADE),
                trip: None,
                riding: false,
            },
            hovered: None,
            hover_shade: Shade::Hover,
            next_key: 1,
            changed: None,
            moved_from: None,
            placed: Vec::new(),
            unit: None,
        }
    }

    /// 选中的那一段没变，只是换到了别的格（[`List::carries_selection`]）：那一块还是它的，贴着条目走。选中刚换、
    /// 还没排过版的，各块还在再早的选中那里：不是这一段的不动，等排版时对上。
    pub(super) fn carry(&mut self, old: &Selection, new: &Selection) {
        let (from, to) = (&old.ranges()[0], new.ranges()[0].start);
        for block in &mut self.blocks {
            let start = block.items.start.max(from.start);
            let end = block.items.end.min(from.end);
            if start < end {
                block.items = start - from.start + to..end - from.start + to;
            }
        }
    }

    /// 选中从 `old` 换成 `new`：下次排版时对上各块。只多了一个、焦点在它上面的（Ctrl 点加上）
    /// 从原来焦点那块分出来。
    pub(super) fn selection_changed(&mut self, old: &Selection, new: &Selection) {
        let added_one = new.len() == old.len() + 1
            && new
                .cursor()
                .is_some_and(|cursor| !old.contains(cursor) && new.contains(cursor));
        let source = old.cursor().filter(|_| added_one);
        self.changed = Some(source);
        self.moved_from = match old.ranges() {
            [range]
                if new
                    .ranges()
                    .iter()
                    .all(|kept| kept.end <= range.start || kept.start >= range.end) =>
            {
                Some(range.clone())
            }
            _ => None,
        };
    }

    /// 条目换了格（[`List::reweave`]）：只有网格会，一块就是一格。原来的地方不算数了，下次排版直接在新的地方。
    pub(super) fn renumber(&mut self, moved: impl Fn(usize) -> usize) {
        let blocks = self.blocks.iter_mut().chain(&mut self.leaving);
        for block in blocks.chain([&mut self.hover]) {
            let slot = moved(block.items.start);
            block.items = slot..slot + 1;
        }
        self.hovered = self.hovered.map(moved);
    }

    pub(super) fn step(&mut self, seconds: f64) {
        for block in self.blocks.iter_mut().chain(&mut self.leaving) {
            block.step(seconds);
        }
        self.leaving.retain(|block| !block.shown.is_settled());
        self.hover.step(seconds);
    }

    pub(super) fn is_settled(&self) -> bool {
        self.blocks.iter().all(Block::is_settled)
            && self.leaving.is_empty()
            && self.hover.is_settled()
    }

    /// 现在各块的样子：（key、内容里的范围、浓淡、是不是悬停那块）。
    fn looks(&self, unit: (f64, f64)) -> Vec<(u64, Rect, u8, Shade)> {
        // 淡出中的垫在最下面：选中的底是换上去的（[`PaintCx::lay`]），盖在上面会把下面实的那块挖淡。
        self.leaving
            .iter()
            .chain(&self.blocks)
            .map(|block| {
                let (rect, alpha) = block.look(unit);
                (block.key, rect, alpha, Shade::Selected)
            })
            .chain(std::iter::once({
                let (rect, alpha) = self.hover.look(unit);
                (self.hover.key, rect, alpha, self.hover_shade)
            }))
            .collect()
    }

    /// 动画推到了新的样子（要重排）。
    pub(super) fn moved(&self, unit: (f64, f64)) -> bool {
        self.looks(unit) != self.placed
    }

    /// 托底的描述，各块按上次排版摆的样子，四面缩进 `gap`。
    pub(super) fn backdrop<S: 'static>(&self, gap: (f32, f32)) -> Element<S> {
        Element::new(Backdrop {
            gap,
            glows: self.placed.clone(),
        })
    }
}

impl<S: 'static> List<S> {
    /// 新的描述里选中的还是原来连着的那几个，只是前面多了、少了条目，换到了别的格。
    pub(super) fn carries_selection(&self, incoming: &Self) -> bool {
        let ([was], [now]) = (self.selection.ranges(), incoming.selection.ranges()) else {
            return false;
        };
        let key = |list: &Self, index| key_at(list.order.as_ref(), index);
        was.len() == now.len()
            && self.order.is_some()
            && incoming.order.is_some()
            && key(self, was.start) == key(incoming, now.start)
            && key(self, was.end - 1) == key(incoming, now.end - 1)
    }

    /// 第 `items` 这一段（同一行或连着的几行）底色该在的地方：上下边（按行高算）、左右边（第几列）。
    fn glow_target(&self, items: &Range<usize>) -> ((f64, f64), (f64, f64)) {
        let row = f64::from(self.row_height);
        let (top, _, column) = self.lines.place(items.start);
        let (last, _, _) = self.lines.place(items.end - 1);
        let column = column as f64;
        ((top / row, last / row + 1.0), (column, column + 1.0))
    }

    /// `items` 这一段画出来是不是一块（列表里同一组的几行，网格里一格）。
    fn one_run(&self, items: &Range<usize>) -> bool {
        match self.cell_width {
            Some(_) => items.len() == 1,
            None => items.end <= self.count && self.lines.same_span(items.start, items.end - 1),
        }
    }

    /// 不在看得见的条目里的 `items` 那一块从哪滑进来：它真在的地方远的话一路滑过来拖着很长一条，所以从
    /// 看得见的那几行外面紧挨着、它在的那一边进来。
    fn entering_place(&self, items: &Range<usize>) -> ((f64, f64), (f64, f64)) {
        let ((top, bottom), columns) = self.glow_target(items);
        let first = self
            .glow_target(&(self.items.start..self.items.start + 1))
            .0
             .0;
        let last = self.glow_target(&(self.items.end - 1..self.items.end)).0 .1;
        let height = bottom - top;
        let top = top.clamp(first - height, last);
        ((top, top + height), columns)
    }

    /// 要滑的块离看得见的那几行很远（按键跳了好几屏，或者滚出去了）：先挪到它那一边外面紧挨着，再滑。
    fn brought_near(&self, mut block: Block) -> Block {
        let (top, bottom) = block.rows.edges();
        let first = self
            .glow_target(&(self.items.start..self.items.start + 1))
            .0
             .0;
        let last = self.glow_target(&(self.items.end - 1..self.items.end)).0 .1;
        if bottom <= first || top >= last {
            let height = bottom - top;
            let top = top.clamp(first - height, last);
            block.rows.jump_to(top, top + height);
        }
        block
    }

    fn entering_block(&mut self, items: Range<usize>) -> Block {
        let ((top, bottom), (left, right)) = self.entering_place(&items);
        let key = self.glows.next_key;
        self.glows.next_key += 1;
        Block {
            key,
            items,
            rows: JellySpan::new(top, bottom),
            columns: JellySpan::new(left, right),
            shown: Spring::new(1.0, SpringParams::FADE),
            trip: None,
            riding: false,
        }
    }

    /// 看得见的选中分成的各段：列表里连着、同一组的几行一段，网格里一格一段。
    fn selected_runs(&self) -> Vec<Range<usize>> {
        let visible = &self.items;
        let grid = self.cell_width.is_some();
        let mut runs = Vec::new();
        for range in self.selection.ranges() {
            let (start, end) = (range.start.max(visible.start), range.end.min(visible.end));
            let mut at = start;
            while at < end {
                let mut stop = at + 1;
                while !grid && stop < end && self.lines.same_span(at, stop) {
                    stop += 1;
                }
                runs.push(at..stop);
                at = stop;
            }
        }
        runs
    }

    /// 选中的各块对上现在看得见的各段：和原来重叠的那块伸缩过去；选中变了时，原来只有一块没对上、
    /// 现在也只多出一段的整块滑过去，Ctrl 点加上的从焦点那块分出来，其余的就地出现；没对上的旧块
    /// 选中变了就淡出，滚出去的直接丢。选中没变时（滚动、重排）要去的地方没变就不动它，正在滑的
    /// 接着滑；变了（列数、分组变了）直接放过去。
    pub(super) fn sync_glows(&mut self, rearrangement: Rearrangement) {
        let unit = self.glow_unit();
        let usable = unit.0 > 0.0 && unit.1 > 0.0;
        if let Some(was) = self.glows.unit.filter(|was| usable && *was != unit) {
            let glows = &mut self.glows;
            for block in glows.blocks.iter_mut().chain(&mut glows.leaving) {
                block.rescale(was, unit);
            }
            glows.hover.rescale(was, unit);
        }
        if usable {
            self.glows.unit = Some(unit);
        }
        let changed = self.glows.changed.take();
        let moved_from = self.glows.moved_from.take();
        let runs = self.selected_runs();
        let mut old = std::mem::take(&mut self.glows.blocks);
        let mut blocks = Vec::with_capacity(runs.len());
        let mut fresh = Vec::new();
        for run in runs {
            let overlapping = old
                .iter()
                .position(|block| block.items.start < run.end && run.start < block.items.end);
            match overlapping {
                Some(index) => blocks.push((old.swap_remove(index), run)),
                None => fresh.push(run),
            }
        }
        if changed.is_some() && fresh.len() == 1 {
            // 原来那块看得见就是它；滚出去了从看得见的那几行外面进来。
            let moving = match old.len() {
                1 => old.pop().map(|block| self.brought_near(block)),
                0 => moved_from
                    .filter(|range| self.one_run(range))
                    .map(|range| self.entering_block(range)),
                _ => None,
            };
            if let Some(block) = moving {
                blocks.push((block, fresh.pop().expect("刚看过有一段")));
            }
        }
        // 看得见的里没多出哪一段就不用：一行都露不出来时也没有「看得见的那几行外面」。
        let source = changed
            .flatten()
            .filter(|source| !fresh.is_empty() && *source < self.count)
            .map(|source| {
                match blocks
                    .iter()
                    .find(|(block, _)| block.items.contains(&source))
                {
                    Some((block, _)) => {
                        (Some(block.key), block.rows.edges(), block.columns.edges())
                    }
                    None => {
                        let (rows, columns) = self.entering_place(&(source..source + 1));
                        (None, rows, columns)
                    }
                }
            });
        let unit = self.glow_unit();
        let mut synced: Vec<Block> = blocks
            .into_iter()
            .map(|(mut block, run)| {
                let ((top, bottom), (left, right)) = self.glow_target(&run);
                // 选中没变、换了排列：条目一路滑（见 [`super::motion`]），底色贴着它们走。
                if changed.is_none() && rearrangement != Rearrangement::Unchanged {
                    block.trip = None;
                    block.riding = true;
                }
                if !block.riding && block.aimed() != ((top, bottom), (left, right)) {
                    block.trip = None;
                    block.rows.set_own_length((bottom - top).max(1.0));
                    // 选中没变（滚动、改宽度）：直接在那；选中变了的滑过去。
                    if changed.is_none() {
                        block.rows.jump_to(top, bottom);
                        block.columns.jump_to(left, right);
                    } else {
                        block.rows.move_to(top, bottom);
                        block.columns.move_to(left, right);
                    }
                }
                block.items = run;
                block
            })
            .collect();
        // 选中变了才出现的（全选、拉框）、整块换过来的淡入；滚进来的本来就在。
        let fades_in = changed.is_some() || rearrangement == Rearrangement::Arrived;
        for run in fresh {
            let ((top, bottom), (left, right)) = self.glow_target(&run);
            let key = self.glows.next_key;
            self.glows.next_key += 1;
            let mut block = Block {
                key,
                items: run.clone(),
                rows: JellySpan::new(top, bottom),
                columns: JellySpan::new(left, right),
                shown: Spring::new(f64::from(u8::from(!fades_in)), SpringParams::FADE),
                trip: None,
                riding: false,
            };
            block.shown.set_target(1.0);
            block.rows.set_own_length((bottom - top).max(1.0));
            // Ctrl 点加上的那一格：从原来那块那里拽出来、掐断、飞过去、撑开（见 [`Trip`]）。
            if let Some((origin, rows, columns)) = source {
                // 从原来那块分出来的一出来就看得见。
                block.shown.jump_to(1.0);
                let (across, down) = (left - columns.0, top - rows.0);
                let vertical = down.abs() * unit.1 >= across.abs() * unit.0;
                let forward = if vertical { down > 0.0 } else { across > 0.0 };
                // 舌头：后头埋在原来那块里，前头伸出原来那块朝目标那一头。
                let from = if vertical { rows } else { columns };
                let edge = if forward { from.1 } else { from.0 };
                let (reach, root) = match forward {
                    true => (edge + REACH, edge - 0.5),
                    false => (edge - REACH, edge + 0.5),
                };
                let tongue = (root.min(reach), root.max(reach));
                block.rows.jump_to(rows.0, rows.1);
                block.columns.jump_to(columns.0, columns.1);
                match vertical {
                    true => block.rows.drift_to(tongue.0, tongue.1),
                    false => block.columns.drift_to(tongue.0, tongue.1),
                }
                let mut girth = Spring::new(1.0, SpringParams::FADE);
                girth.set_target(TONGUE);
                block.trip = Some(Trip {
                    rows: (top, bottom),
                    columns: (left, right),
                    vertical,
                    forward,
                    reach,
                    stage: Stage::Pull,
                    girth,
                });
                if let Some(origin) =
                    origin.and_then(|key| synced.iter_mut().find(|block| block.key == key))
                {
                    match vertical {
                        true => origin.rows.tug(forward, TUG),
                        false => origin.columns.tug(forward, TUG),
                    }
                }
            }
            synced.push(block);
        }
        if changed.is_some() {
            for mut block in old {
                block.shown.retune(SpringParams::FADE_OUT);
                block.shown.set_target(0.0);
                self.glows.leaving.push(block);
            }
        }
        self.glows.blocks = synced;
    }

    /// 指针挪到第 `item` 个条目上（`None` 是不在条目上）：悬停那块滑过去；从外面进来的就在那里淡入。
    pub(super) fn hover_over(&mut self, item: Option<usize>) {
        self.glide_hover(item, Shade::Hover);
    }

    /// 拖着的文件停在能放进去的第 `item` 个条目上（`None` 是没停在能放的上面）：悬停那块换成能放进去的样子
    /// 滑过去。
    pub(super) fn drop_over(&mut self, item: Option<usize>) {
        self.glide_hover(item, Shade::Drop);
    }

    /// 拖着的文件停着不动、内容在底下挪了（拖到边上自己滚、打开了文件夹），能放进去的换成了第 `item` 个：那块
    /// 直接到那里，和 [`Self::hover_lands_on`] 一个道理。
    pub(super) fn drop_lands_on(&mut self, item: Option<usize>) {
        if item.is_some() {
            self.glows.hover_shade = Shade::Drop;
        }
        self.hover_lands_on(item);
    }

    /// 悬停那块去第 `item` 个条目，画成 `shade`；走开时原样淡出。
    fn glide_hover(&mut self, item: Option<usize>, shade: Shade) {
        if item.is_some() {
            self.glows.hover_shade = shade;
        }
        let Some(((top, bottom), (left, right))) = self.rehover(item) else {
            return;
        };
        let hover = &mut self.glows.hover;
        if hover.shown.value() < 0.05 {
            hover.rows.jump_to(top, bottom);
            hover.columns.jump_to(left, right);
        } else {
            hover.rows.move_to(top, bottom);
            hover.columns.move_to(left, right);
        }
    }

    /// 内容在不动的指针底下滚过去，指针下面换成了第 `item` 个，或者还是它、但占的格子换了样（列表换成网格、窗口
    /// 变宽了）：悬停那块直接到那里。滑过去的话一路落在指针后面，被内容带走一大截再追回来（2026-12-14 用户：
    /// 「滚动画面高亮会错位」）。
    pub(super) fn hover_lands_on(&mut self, item: Option<usize>) {
        self.rehover(item);
        let Some(item) = self.glows.hovered else {
            return;
        };
        let target = self.glow_target(&(item..item + 1));
        let hover = &mut self.glows.hover;
        if hover.aimed() != target {
            let ((top, bottom), (left, right)) = target;
            hover.rows.jump_to(top, bottom);
            hover.columns.jump_to(left, right);
        }
    }

    /// 悬停换到第 `item` 个条目上，不在条目上的淡出：换了一个的话给出悬停那块要去的地方（行、列）。
    fn rehover(&mut self, item: Option<usize>) -> Option<((f64, f64), (f64, f64))> {
        let item = item.filter(|item| *item < self.count && self.band.is_none());
        if item == self.glows.hovered {
            return None;
        }
        self.glows.hovered = item;
        let Some(item) = item else {
            self.glows.hover.shown.set_target(0.0);
            return None;
        };
        let target = self.glow_target(&(item..item + 1));
        let hover = &mut self.glows.hover;
        hover.items = item..item + 1;
        hover.shown.set_target(1.0);
        Some(target)
    }

    /// 悬停那块亮着的那一项能选，指针是手形；空白处、滚动条、只给人看的项上是普通箭头。
    pub(super) fn item_pointer(&self) -> PointerShape {
        let item = self.glows.hovered.filter(|item| !self.is_inert(*item));
        hand(self.on_select.is_some() && item.is_some() && !self.scroller.gutter_hovered())
    }

    /// 内容里 `(x, y)`（物理像素）那一格是第几个条目：整格都算（悬停用；点中只算排了东西的那块）。
    pub(super) fn item_under(&self, (x, y): (f64, f64)) -> Option<usize> {
        let scale = f64::from(self.scroller.scale());
        let (x, y) = (x, y / scale);
        if x < 0.0 || y < 0.0 || y >= self.lines.height() || self.cell_pixels <= 0.0 {
            return None;
        }
        let line = self.lines.lines_between(y, y + 1e-3).start;
        let items = self.lines.line_items(line);
        let column = (x / self.cell_pixels).floor() as usize;
        (column < self.lines.columns())
            .then(|| items.start + column)
            .filter(|item| items.contains(item))
    }

    /// 排版时把各块摆到托底上，托底放在内容的原点（`origin`，见 [`List::to_content`]）。
    pub(super) fn place_glows(
        &mut self,
        cx: &mut LayoutCx<'_, S>,
        backdrop: NodeId,
        origin: (f64, f64),
    ) {
        self.glows.placed = self.glows.looks(self.glow_unit());
        let node = cx.update_child(backdrop, self.glows.backdrop(self.glow_gap()));
        cx.measure(node, Constraints::tight(0.0, 0.0));
        cx.place(node, origin.0 as f32, origin.1 as f32);
    }

    /// 贴着条目走的底色（[`Block::riding`]）：画在它那几个条目这一帧画的地方，浓淡也跟着；条目都到了就停在
    /// 该在的地方。要在摆完条目以后调用。
    pub(super) fn ride_glows(&mut self) {
        let unit = self.glow_unit();
        for index in 0..self.glows.blocks.len() {
            if !self.glows.blocks[index].riding {
                continue;
            }
            let items = self.glows.blocks[index].items.clone();
            let over = self.motion.drawn_over(&items);
            let ((top, bottom), (left, right)) = self.glow_target(&items);
            let block = &mut self.glows.blocks[index];
            match over {
                Some((rect, shown, true)) => {
                    let rows = |value: i32| f64::from(value) / unit.1;
                    let columns = |value: i32| f64::from(value) / unit.0;
                    block.rows.jump_to(rows(rect.y), rows(rect.bottom()));
                    block
                        .columns
                        .jump_to(columns(rect.x), columns(rect.right()));
                    block.shown.jump_to(f64::from(shown));
                }
                _ => {
                    block.riding = false;
                    block.rows.jump_to(top, bottom);
                    block.columns.jump_to(left, right);
                    block.shown.set_target(1.0);
                }
            }
        }
    }

    pub(super) fn glow_gap(&self) -> (f32, f32) {
        match self.cell_width {
            Some(_) => TILE_GAP,
            None => ROW_GAP,
        }
    }

    /// 一列多宽、一行多高（物理像素）：底色的位置按它们换算。
    pub(super) fn glow_unit(&self) -> (f64, f64) {
        (
            self.cell_pixels,
            f64::from(self.row_height * self.scroller.scale()),
        )
    }
}

/// 托底：零大小、放在内容的原点上（随内容滚），各块底色是它的子控件。
pub(super) struct Backdrop {
    gap: (f32, f32),
    /// 各块：key、相对内容原点的范围（物理像素）、浓淡、画成什么样。
    glows: Vec<(u64, Rect, u8, Shade)>,
}

impl<S: 'static> Widget<S> for Backdrop {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Backdrop = newer(newer_widget);
        let change = Change::layout_if(&(self.gap, &self.glows), &(incoming.gap, &incoming.glows));
        *self = incoming;
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(
            self.glows
                .iter()
                .map(|(key, _, alpha, shade)| {
                    let mut element = Element::new(Glow {
                        gap: self.gap,
                        alpha: *alpha,
                        shade: *shade,
                    });
                    element.key = Some(hash_key(&("glow", key)));
                    element
                })
                .collect(),
        )
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, _constraints: Constraints) -> Extent {
        for (child, (_, rect, _, _)) in cx.children().into_iter().zip(&self.glows) {
            cx.measure(
                child,
                Constraints::tight(rect.width.max(0) as f32, rect.height.max(0) as f32),
            );
            cx.place(child, rect.x as f32, rect.y as f32);
        }
        Extent::ZERO
    }
}

crate::into_element!(Backdrop);

/// 一块底色（[`Shade`]），四面缩进 `gap`。
#[derive(PartialEq)]
pub(crate) struct Glow {
    gap: (f32, f32),
    alpha: u8,
    shade: Shade,
}

impl<S: 'static> Widget<S> for Glow {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Glow = newer(newer_widget);
        let change = Change::paint_if(self, &incoming);
        *self = incoming;
        change
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        if self.alpha == 0 {
            return;
        }
        let palette = &cx.theme.palette;
        let (beside, above) = (cx.px(self.gap.0).round(), cx.px(self.gap.1).round());
        let mut rect = cx.bounds;
        rect.x += beside as i32;
        rect.width -= 2 * beside as i32;
        rect.y += above as i32;
        rect.height -= 2 * above as i32;
        let alpha = f32::from(self.alpha) / 255.0;
        let radius = cx.px(cx.theme.radius.row);
        match self.shade {
            Shade::Hover => {
                painter.fill_rounded_rect(rect, radius, palette.state_layer(HOVER_LAYER * alpha))
            }
            Shade::Selected => cx.lay(painter, rect, radius, palette.accent_soft.faded(alpha)),
            Shade::Drop => paint_drop_target(painter, cx, rect, radius, alpha),
        }
    }
}

crate::into_element!(Glow);

/// 拖着文件停在能放进去的地方（列表里的文件夹、侧栏的一项）：强调色的淡底围一圈强调色的边，浓淡是 `alpha`。
pub(crate) fn paint_drop_target(
    painter: &mut Painter,
    cx: &PaintCx<'_>,
    rect: Rect,
    radius: f32,
    alpha: f32,
) {
    let palette = &cx.theme.palette;
    painter.fill_rounded_rect(rect, radius, palette.accent_soft.faded(alpha));
    let edge = palette.accent.faded(alpha);
    painter.stroke_rounded_rect(rect, radius, cx.px(DROP_EDGE), edge);
}
