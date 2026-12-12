//! 列表：几十万行也只生成看得见的那几行；滚动时挪像素，只画新露出来的行。

use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

use tondo::{Painter, Spring, SpringParams};

use super::scroller::{Scroller, GUTTER};
use crate::element::{hash_key, Element, Key};
use crate::theme::Tone;
use crate::units::{fill, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, PaintCx, Slot, Status,
    Widget,
};

/// 滚轮一格滚几行。
const ROWS_PER_STEP: f64 = 3.0;

type RowBuilder<S> = Rc<dyn Fn(&S, usize) -> Element<S>>;
type RowKey<S> = Rc<dyn Fn(&S, usize) -> Key>;

pub struct List<S: 'static> {
    count: usize,
    /// 行高（逻辑像素）。
    row_height: f32,
    build: RowBuilder<S>,
    key: Option<RowKey<S>>,
    background: Option<Tone>,
    frame: Frame,
    scroller: Scroller,
    /// 现在生成了哪几行：第一个子控件是选中块，接着是这些行，最后一个是滑块。
    rows: Range<usize>,
    selected: Option<usize>,
    /// 选中块的顶边（逻辑像素，内容里的位置）：换选中时滑过去。
    pill: Spring,
    /// 上次排版放选中块的位置（物理像素）。
    placed_pill: i64,
}

/// `count` 行、每行 `row_height` 逻辑像素高的列表，第 `index` 行由 `row` 生成。只生成看得见的
/// 那几行。行默认按位置认；条目会插入、删除、换顺序的，用 `.key(…)` 按条目认，悬停和动画才跟着
/// 条目走。底色的规矩和 [`crate::scroll`] 一样。
pub fn list<S: 'static>(
    count: usize,
    row_height: f32,
    row: impl Fn(&S, usize) -> Element<S> + 'static,
) -> List<S> {
    List {
        count,
        row_height,
        build: Rc::new(row),
        key: None,
        background: None,
        frame: Frame {
            width: fill(),
            height: fill(),
        },
        scroller: Scroller::new(),
        rows: 0..0,
        selected: None,
        pill: Spring::new(0.0, SpringParams::MOTION),
        placed_pill: 0,
    }
}

impl<S: 'static> List<S> {
    /// 第 `index` 行是哪个条目。
    pub fn key<K: Hash>(mut self, key: impl Fn(&S, usize) -> K + 'static) -> Self {
        self.key = Some(Rc::new(move |app, index| hash_key(&key(app, index))));
        self
    }

    /// 选中第几行：底下垫一块强调色的淡底，换行时滑过去，并且滚到看得见。
    pub fn selected(mut self, index: impl Into<Option<usize>>) -> Self {
        self.selected = index.into();
        if let Some(index) = self.selected {
            self.pill.jump_to(index as f64 * f64::from(self.row_height));
        }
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

    fn row(&self, app: &S, index: usize) -> Element<S> {
        let mut element = (self.build)(app, index);
        element.key = Some(match &self.key {
            Some(key) => key(app, index),
            None => index as Key,
        });
        element
    }

    /// 生成的行换成 `range` 这几行：还在的留着，滚出去的删掉，滚进来的新建。
    fn materialize(&mut self, cx: &mut LayoutCx<'_, S>, range: Range<usize>) {
        let children = cx.children();
        let (pill, thumb) = (children[0], *children.last().expect("最后一个子控件是滑块"));
        let slots: Vec<Slot<S>> = [Slot::Keep(pill)]
            .into_iter()
            .chain(range.clone().map(|index| match self.rows.contains(&index) {
                true => Slot::Keep(children[1 + index - self.rows.start]),
                false => Slot::New(self.row(cx.app(), index)),
            }))
            .chain([Slot::Keep(thumb)])
            .collect();
        cx.set_children(slots);
        self.rows = range;
    }
}

impl<S: 'static> Widget<S> for List<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: List<S> = newer(newer_widget);
        let sizing = (self.count, self.row_height, self.frame);
        let incoming_sizing = (incoming.count, incoming.row_height, incoming.frame);
        let mut change = Change::layout_if(&sizing, &incoming_sizing)
            | Change::paint_if(&self.background, &incoming.background);
        if self.selected != incoming.selected {
            if let Some(index) = incoming.selected {
                let top = index as f64 * f64::from(incoming.row_height);
                if self
                    .scroller
                    .reveal(top, top + f64::from(incoming.row_height))
                    || self.selected.is_none()
                {
                    self.pill.jump_to(top);
                } else {
                    self.pill.set_target(top);
                }
            }
            self.selected = incoming.selected;
            change |= Change::ANIMATE | Change::LAYOUT;
        }
        self.count = incoming.count;
        self.row_height = incoming.row_height;
        self.build = incoming.build;
        self.key = incoming.key;
        self.background = incoming.background;
        self.frame = incoming.frame;
        change
    }

    /// 应用状态变了：看得见的几行都重新生成，按 key 对上原来的，只动变了的。
    fn children(&mut self, app: &S) -> Children<S> {
        self.rows = self.rows.start.min(self.count)..self.rows.end.min(self.count);
        let mut children = vec![Element::new(Pill)];
        children.extend(self.rows.clone().map(|index| self.row(app, index)));
        children.push(self.scroller.thumb_element());
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let row = f64::from(self.row_height * scale);
        let content = self.count as f64 * f64::from(self.row_height);
        let own = constraints.fit(
            self.frame,
            Extent::new(constraints.max.width, (content * f64::from(scale)) as f32),
            scale,
        );
        let offset = self
            .scroller
            .arrange(content, f64::from(own.height / scale), scale) as f64;
        let first = ((offset / row).floor() as usize).min(self.count);
        let last = (((offset + f64::from(own.height)) / row).ceil() as usize).min(self.count);
        if (first..last) != self.rows {
            self.materialize(cx, first..last);
        }
        let children = cx.children();
        let row_constraints = Constraints::tight((own.width - GUTTER * scale).max(0.0), row as f32);
        for (index, child) in self.rows.clone().zip(&children[1..children.len() - 1]) {
            cx.measure(*child, row_constraints);
            cx.place(*child, 0.0, (index as f64 * row - offset) as f32);
        }
        self.placed_pill = (self.pill.value() * f64::from(scale)).round() as i64;
        let pill_size = if self.selected.is_some() {
            row_constraints
        } else {
            Constraints::tight(0.0, 0.0)
        };
        cx.measure(children[0], pill_size);
        cx.place(children[0], 0.0, (self.placed_pill as f64 - offset) as f32);
        let thumb = &children[children.len() - 1..];
        self.scroller.place_thumb(cx, thumb[0], own);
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

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        self.scroller
            .event(event, cx, ROWS_PER_STEP * f64::from(self.row_height))
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let scrolled = self.scroller.animate(seconds);
        self.pill.step(seconds);
        let pill = (self.pill.value() * f64::from(self.scroller.scale())).round() as i64;
        Animation {
            change: scrolled.change | Change::layout_if(&self.placed_pill, &pill),
            running: scrolled.running || !self.pill.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic List);

/// 垫在选中行底下的淡底。位置、大小由列表定。
struct Pill;

impl<S: 'static> Widget<S> for Pill {
    fn merge(&mut self, _newer: Box<dyn Widget<S>>) -> Change {
        Change::NONE
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.min
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let inset = cx.px(1.0).round() as i32;
        let mut rect = cx.bounds;
        rect.y += inset;
        rect.height -= 2 * inset;
        painter.fill_rounded_rect(
            rect,
            cx.px(cx.theme.radius.row),
            cx.theme.palette.accent_soft,
        );
    }
}

crate::into_element!(Pill);
