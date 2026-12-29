//! 拖着换先后：按住一项上下拖，它浮起来跟着指针走，同一层的别的项滑开让位，下面的几层跟着它；按住小标题拖的是
//! 整组，点小标题能收起这一组。松手把新的先后交给应用，应用改掉，各行从画着的地方落到新位置。按住没挪开就松手是选了它。

use std::ops::Range;
use std::rc::Rc;

use tondo::PointerButton;

use super::super::reorder::nearest;
use super::nest::NestLanding;
use super::rows::RowKind;
use super::{Fold, Nav};
use crate::widget::{Change, Event, EventCx, Status};

/// 挪开这么远（逻辑像素）才算拖：点一下就会换地方、挂载设备，点的时候手带着动一点不能当成拖。
const THRESHOLD: f64 = 8.0;

/// 按住的那一行。
pub(super) struct Grab {
    pub(super) row: usize,
    /// 按下时、现在指针的竖坐标（窗口里的物理像素）。
    from: f64,
    at: f64,
    /// 挪开过 [`THRESHOLD`]，在拖了。
    dragging: bool,
    /// 能套的那组：松手会落在哪。
    landing: Option<NestLanding>,
}

/// 拖着的那一块现在怎么样：是哪几行，松手后各行从上到下的先后，它的顶画在哪（逻辑像素）。
pub(super) struct Dragged {
    pub(super) block: Range<usize>,
    pub(super) order: Vec<usize>,
    pub(super) top: f32,
}

impl<S: 'static, T: PartialEq + Clone + 'static> Nav<S, T> {
    /// 按着小标题拖着换组的先后，松手时 `action` 拿到新的先后：依次是原来的第几组。没有小标题的组自己拖不起来，
    /// 别的组能拖到它前面。
    pub fn on_arrange_sections(mut self, action: impl Fn(&mut S, Vec<usize>) + 'static) -> Self {
        self.arrange_sections = Some(Rc::new(action));
        self
    }

    /// 拖着换一组里各项的先后，松手时 `action` 拿到是第几组、和它同一层的那几项新的先后。按下先不选，松手才选。
    pub fn on_arrange(mut self, action: impl Fn(&mut S, usize, Vec<T>) + 'static) -> Self {
        self.arrange = Some(Rc::new(action));
        self
    }

    /// 按在第 `row` 行上归不归这里管：能换先后时每一项都是（拖不起来的也是松手才选），还有点了收起一组的小标题。
    fn presses(&self, row: usize) -> bool {
        match self.rows[row].kind {
            RowKind::Entry(_) => self.arrange.is_some(),
            RowKind::Caption => self.draggable(row) || self.fold(row).is_some(),
            RowKind::Note | RowKind::Drawn => false,
        }
    }

    /// 第 `row` 行是点了能收起一组的小标题时，怎么收。
    fn fold(&self, row: usize) -> Option<&Fold<S>> {
        let row = &self.rows[row];
        match row.kind {
            RowKind::Caption => self.sections[row.section].fold.as_ref(),
            RowKind::Entry(_) | RowKind::Note | RowKind::Drawn => None,
        }
    }

    /// 第 `row` 行按住了拖不拖得起来。
    fn draggable(&self, row: usize) -> bool {
        match self.rows[row].kind {
            RowKind::Caption => {
                let caption = &self.sections[self.rows[row].section].caption;
                self.arrange_sections.is_some() && !caption.is_empty()
            }
            RowKind::Entry(_) => {
                self.arrange.is_some() && self.entry(row).is_some_and(|entry| !entry.fixed)
            }
            RowKind::Note | RowKind::Drawn => false,
        }
    }

    /// 拖第 `row` 行带着走的一块：小标题是整组，一项是它和它下面的几层。
    pub(super) fn block(&self, row: usize) -> Range<usize> {
        let section = self.rows[row].section;
        let mut end = row + 1;
        while end < self.rows.len() && self.rows[end].section == section {
            let follows = match (self.entry(row), self.entry(end)) {
                (None, _) => true,
                (Some(top), Some(next)) => next.depth > top.depth,
                (Some(_), None) => false,
            };
            if !follows {
                break;
            }
            end += 1;
        }
        row..end
    }

    /// 能和第 `row` 行换先后的几块，挨着、从上到下：小标题是所有的组，一项是同一层的。
    pub(super) fn siblings(&self, row: usize) -> Vec<Range<usize>> {
        let Some(entry) = self.entry(row) else {
            return (0..self.rows.len())
                .filter(|index| self.rows[*index].kind == RowKind::Caption)
                .map(|caption| self.block(caption))
                .collect();
        };
        let (section, depth) = (self.rows[row].section, entry.depth);
        let deep = |index: usize| {
            self.rows[index].section == section
                && self
                    .entry(index)
                    .is_some_and(|entry| !entry.fixed && entry.depth >= depth)
        };
        let mut first = row;
        while first > 0 && deep(first - 1) {
            first -= 1;
        }
        let mut blocks = Vec::new();
        while first < self.rows.len() && deep(first) {
            let block = self.block(first);
            first = block.end;
            blocks.push(block);
        }
        blocks
    }

    /// 拖着的那一块；没在拖是 `None`。
    pub(super) fn dragged(&self) -> Option<Dragged> {
        let grab = self.grab.as_ref().filter(|grab| grab.dragging)?;
        let block = self.block(grab.row);
        let resting = self.tops(&self.described()).0[grab.row];
        let moved = ((grab.at - grab.from) / f64::from(self.scale)) as f32;
        if self.nesting(grab.row) {
            let (highest, lowest) = self.nest_range(grab.row);
            return Some(Dragged {
                block,
                order: self.described(),
                top: (resting + moved).clamp(highest, lowest),
            });
        }
        let siblings = self.siblings(grab.row);
        // 放到第几个就照那样排一遍，看它的顶在哪：各组高矮不一样，隔多远也看在不在头上。
        let places: Vec<(Vec<usize>, f32)> = (0..siblings.len())
            .map(|to| {
                let order = self.order_with(&siblings, &block, to);
                let top = self.tops(&order).0[grab.row];
                (order, top)
            })
            .collect();
        let top = (resting + moved).clamp(places[0].1, places[places.len() - 1].1);
        let order = nearest(places, top);
        Some(Dragged { block, order, top })
    }

    /// `block` 这一块放到它那一层（`siblings`）的第 `to` 个时，各行从上到下的先后。
    pub(super) fn order_with(
        &self,
        siblings: &[Range<usize>],
        block: &Range<usize>,
        to: usize,
    ) -> Vec<usize> {
        let others: Vec<&Range<usize>> = siblings.iter().filter(|other| *other != block).collect();
        let (first, last) = (siblings[0].start, siblings[siblings.len() - 1].end);
        (0..first)
            .chain(others[..to].iter().flat_map(|other| (*other).clone()))
            .chain(block.clone())
            .chain(others[to..].iter().flat_map(|other| (*other).clone()))
            .chain(last..self.rows.len())
            .collect()
    }

    /// 描述里的先后。
    pub(super) fn described(&self) -> Vec<usize> {
        (0..self.rows.len()).collect()
    }

    /// 按住、拖着、松手。不归这里管的是 `None`。
    pub(super) fn arrange_event(
        &mut self,
        event: &Event,
        cx: &mut EventCx<'_, S>,
    ) -> Option<Status> {
        match *event {
            Event::PointerPressed {
                y,
                button: PointerButton::Primary,
                ..
            } => {
                let row = self.row_at(self.inside(cx, y))?;
                if !self.presses(row) {
                    return None;
                }
                self.grab = Some(Grab {
                    row,
                    from: y,
                    at: y,
                    dragging: false,
                    landing: None,
                });
                cx.capture_pointer();
                Some(Status::Handled)
            }
            Event::PointerMoved { y, .. } => {
                let draggable = self.draggable(self.grab.as_ref()?.row);
                let grab = self.grab.as_mut().expect("刚看过按着");
                grab.at = y;
                grab.dragging |=
                    draggable && (y - grab.from).abs() >= THRESHOLD * f64::from(cx.scale());
                let (row, dragging) = (grab.row, grab.dragging);
                if dragging {
                    self.carried = Some(row);
                    if self.nesting(row) {
                        let landing = self.nest_landing(cx.app(), row, self.inside(cx, y));
                        self.show_landing(landing.as_ref());
                        self.grab.as_mut().expect("正按着").landing = landing;
                    }
                    cx.invalidate(Change::LAYOUT);
                }
                Some(Status::Handled)
            }
            Event::PointerReleased { x, y, .. } => {
                let dragged = self.dragged();
                let grab = self.grab.take()?;
                self.show_landing(None);
                match dragged {
                    Some(_) if self.nesting(grab.row) => {
                        if let Some(landing) = grab.landing {
                            self.nest(grab.row, landing, cx);
                        }
                    }
                    Some(dragged) => self.arranged(grab.row, dragged.order, cx),
                    None if cx.bounds().contains(x, y) => self.choose_row(grab.row, cx),
                    None => {}
                }
                cx.invalidate(Change::LAYOUT);
                Some(Status::Handled)
            }
            Event::HoldCancelled => {
                self.grab.take_if(|grab| grab.dragging)?;
                self.show_landing(None);
                cx.invalidate(Change::LAYOUT);
                Some(Status::Handled)
            }
            _ => None,
        }
    }

    /// 窗口坐标 `y` 离自己的顶多远（逻辑像素）。
    pub(super) fn inside(&self, cx: &EventCx<'_, S>, y: f64) -> f32 {
        (y - f64::from(cx.bounds().y)) as f32 / cx.scale()
    }

    /// 松手时各行从上到下是 `order`：换了先后的告诉应用。
    pub(super) fn arranged(&self, row: usize, order: Vec<usize>, cx: &mut EventCx<'_, S>) {
        if order == self.described() {
            return;
        }
        let siblings = self.siblings(row);
        let moved = order
            .iter()
            .filter(|index| siblings.iter().any(|block| block.start == **index));
        let section = self.rows[row].section;
        match self.rows[row].kind {
            RowKind::Entry(_) => {
                let values = moved
                    .map(|index| self.entry(*index).expect("并排的都是项").value.clone())
                    .collect();
                let action = Rc::clone(self.arrange.as_ref().expect("能拖才拖得起来"));
                cx.update(|app| action(app, section, values));
            }
            RowKind::Caption | RowKind::Note | RowKind::Drawn => {
                let sections = moved.map(|index| self.rows[*index].section).collect();
                let action = Rc::clone(self.arrange_sections.as_ref().expect("能拖才拖得起来"));
                cx.update(|app| action(app, sections));
            }
        }
    }

    /// 按住没挪开就松手：选了那一项，或者收起、展开那一组。
    fn choose_row(&self, row: usize, cx: &mut EventCx<'_, S>) {
        if let Some(fold) = self.fold(row) {
            let on_toggle = Rc::clone(&fold.on_toggle);
            cx.update(move |app| on_toggle(app));
            return;
        }
        let chosen = self
            .entry(row)
            .map(|entry| entry.value.clone())
            .filter(|value| *value != self.selected);
        if let (Some(action), Some(value)) = (self.action.clone(), chosen) {
            cx.update(|app| action(app, value));
        }
    }
}
