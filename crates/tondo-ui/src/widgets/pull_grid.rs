//! 一格格能拖起来的东西（设置里菜单最上面那排按钮）：各格一样大，从左往右排，满一行折到下一行。按住一格拖开，它离开原位跟着
//! 指针走（[`super::pulled_tab`]）；要放到哪由应用定：外面包一层 [`crate::carry_area`]，按 [`CellGrid::slot_at`] 算是第几格，
//! 先照松手以后的样子排给用户看。
//!
//! 换了先后的滑过去，新来的淡入，没了的淡掉；一格的大小、一行几格变了也是滑过去。位置按第几列、第几行记，不按像素：格子
//! 正变宽变窄时照样挨着，不各走各的。

use tondo::{PointerButton, PointerShape, Rect, Spring, SpringParams};

use super::comings::Comings;
use super::pulled_tab::Pulling;
use super::reorder::DRAG_THRESHOLD;
use super::sliding::{sliding, Shows};
use crate::element::{hash_key, Element, Key};
use crate::units::{Axis, Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, Slot, Status, Widget,
};
use crate::{Landing, Pull};

/// 一样大的格子怎么排：一行几格，一格多大（逻辑像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellGrid {
    pub columns: usize,
    pub width: f32,
    pub height: f32,
}

impl CellGrid {
    /// `count` 格排成几行。
    pub fn lines(&self, count: usize) -> usize {
        count.div_ceil(self.columns)
    }

    /// `(x, y)`（逻辑像素，从左上角算）在第几格：左右出了头的算那一行头上的，没排满的地方接着往后数。
    pub fn slot_at(&self, x: f32, y: f32) -> usize {
        let column = ((x / self.width) as usize).min(self.columns - 1);
        (y / self.height) as usize * self.columns + column
    }
}

/// 一格画在第几列、第几行。
struct Place {
    column: Spring,
    line: Spring,
}

impl Place {
    fn new(slot: usize, grid: &CellGrid) -> Self {
        let spring = |at: usize| Spring::new(at as f64, SpringParams::MOTION);
        Self {
            column: spring(slot % grid.columns),
            line: spring(slot / grid.columns),
        }
    }

    fn move_to(&mut self, to: Self) {
        self.column.set_target(to.column.target());
        self.line.set_target(to.line.target());
    }
}

/// 按住的那一格。
struct Grab {
    key: Key,
    from: (f64, f64),
    /// 拖开了：过了手抖的那点距离。
    pulled: bool,
}

pub struct PullGrid<S: 'static> {
    /// 新描述带来的各格和它们的 key，交给树以后就空了。
    cells: Vec<(Key, Element<S>)>,
    comings: Comings<Place>,
    grid: CellGrid,
    /// 这一帧一格画多宽、多高，一共几行：弹簧走到了哪（逻辑像素、行）。
    width: Spring,
    height: Spring,
    lines: Spring,
    pulling: Pulling<S>,
    grab: Option<Grab>,
}

/// `cells` 照 `grid` 排，每格给一个 key，换了先后才认得出谁是谁。
pub fn pull_grid<S: 'static>(cells: Vec<Element<S>>, grid: CellGrid) -> PullGrid<S> {
    let keyed = |(slot, cell): (usize, Element<S>)| {
        let key = cell.key.unwrap_or_else(|| hash_key(&slot));
        (key, cell)
    };
    let cells: Vec<(Key, Element<S>)> = cells.into_iter().enumerate().map(keyed).collect();
    let spring = |at: f64| Spring::new(at, SpringParams::REARRANGE);
    PullGrid {
        comings: Comings::here(places(&cells, &grid)),
        width: spring(f64::from(grid.width)),
        height: spring(f64::from(grid.height)),
        lines: spring(grid.lines(cells.len()) as f64),
        cells,
        grid,
        pulling: Pulling::never(),
        grab: None,
    }
}

fn places<S: 'static>(cells: &[(Key, Element<S>)], grid: &CellGrid) -> Vec<(Key, Place)> {
    let cells = cells.iter().enumerate();
    cells
        .map(|(slot, (key, _))| (*key, Place::new(slot, grid)))
        .collect()
}

impl<S: 'static> PullGrid<S> {
    /// 按住第几格拖开了：它跟着指针走，长得像 `look` 给的那样。指针每挪一下、松手都报（一直是 [`Pull::At`]，在自己上面也算；
    /// [`Pull::Back`] 是按 Esc 不拖了），返回这时松手有没有别处收它：没有就飞回这里它现在的那一格。
    pub fn on_pull(
        mut self,
        look: impl Fn(&S, usize) -> Element<S> + 'static,
        action: impl Fn(&mut S, usize, Pull) -> Landing + 'static,
    ) -> Self {
        self.pulling = Pulling::by(look, action);
        self
    }

    /// 还要着的各格里 `key` 是第几格。
    fn slot_of(&self, key: Key) -> Option<usize> {
        let there = self.comings.seats().iter().filter(|seat| !seat.leaving);
        there.map(|seat| seat.key).position(|each| each == key)
    }

    /// 画在 `place` 的那一格的范围（物理像素，从左上角算）。
    fn rect(&self, place: &Place, scale: f32) -> Rect {
        let (width, height) = (self.width.value(), self.height.value());
        let px = |logical: f64| (logical * f64::from(scale)).round() as i32;
        let (column, line) = (place.column.value(), place.line.value());
        Rect::from_edges(
            px(column * width),
            px(line * height),
            px((column + 1.0) * width),
            px((line + 1.0) * height),
        )
    }

    fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        let places = self.comings.seats_mut().iter_mut();
        let places = places.flat_map(|seat| [&mut seat.what.column, &mut seat.what.line]);
        [&mut self.width, &mut self.height, &mut self.lines]
            .into_iter()
            .chain(places)
    }
}

impl<S: 'static> Widget<S> for PullGrid<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: PullGrid<S> = newer(newer_widget);
        self.grid = incoming.grid;
        self.width.set_target(incoming.width.target());
        self.height.set_target(incoming.height.target());
        self.lines.set_target(incoming.lines.target());
        let now = places(&incoming.cells, &self.grid);
        self.pulling.renew(incoming.pulling, |flying| {
            now.iter().any(|(key, _)| *key == flying)
        });
        self.cells = incoming.cells;
        self.comings.turn_to(now, Place::move_to);
        Change::LAYOUT | Change::ANIMATE
    }

    fn children(&mut self, app: &S) -> Children<S> {
        let mut cells = std::mem::take(&mut self.cells).into_iter();
        let mut children = Vec::with_capacity(self.comings.seats().len() + 1);
        for seat in self.comings.seats() {
            let cell = match seat.leaving {
                true => None,
                false => cells.next().map(|(_, cell)| cell),
            };
            let mut slot = sliding(Axis::Horizontal, Shows::Head, cell);
            slot.key = Some(seat.key);
            children.push(slot);
        }
        children.extend(self.pulling.described(app, |key| self.slot_of(key)));
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let mut children = cx.children();
        if let Some(kept) = self.comings.drop_gone() {
            children = kept.into_iter().map(|seat| children[seat]).collect();
            let kept = children.iter().copied().chain(cx.float());
            cx.set_children(kept.map(Slot::Keep).collect());
        }
        let seats = self.comings.seats();
        self.pulling
            .land(|key| seats.iter().any(|seat| seat.leaving && seat.key == key));
        let scale = cx.scale();
        for (cell, seat) in children.iter().zip(self.comings.seats()) {
            let place = self.rect(&seat.what, scale);
            cx.measure(
                *cell,
                Constraints::tight(place.width as f32, place.height as f32),
            );
            cx.place(*cell, place.x as f32, place.y as f32);
            let shown = self.pulling.seated(seat.key, place, seat.leaving);
            cx.fade(*cell, shown * seat.open());
        }
        let seats = self.comings.seats();
        let there = || seats.iter().filter(|seat| !seat.leaving);
        let slot_of = |key| there().position(|seat| seat.key == key);
        self.pulling.arrange(cx, 0.0, slot_of);
        let whole = Extent::new(
            self.width.value() as f32 * self.grid.columns as f32 * scale,
            (self.height.value() * self.lines.value()) as f32 * scale,
        );
        constraints.fit(Frame::default(), whole, scale)
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } if self.pulling.is_possible() => {
                let (bounds, scale) = (cx.bounds(), cx.scale());
                let inside = (x - f64::from(bounds.x), y - f64::from(bounds.y));
                let mut there = self.comings.seats().iter().filter(|seat| !seat.leaving);
                let under =
                    there.find(|seat| self.rect(&seat.what, scale).contains(inside.0, inside.1));
                let Some(seat) = under else {
                    return Status::Ignored;
                };
                self.grab = Some(Grab {
                    key: seat.key,
                    from: (x, y),
                    pulled: false,
                });
                cx.capture_pointer();
                cx.carry();
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                let Some(grab) = &mut self.grab else {
                    return Status::Ignored;
                };
                let far = (x - grab.from.0).hypot(y - grab.from.1);
                grab.pulled |= far >= DRAG_THRESHOLD * f64::from(cx.scale());
                let (key, pulled) = (grab.key, grab.pulled);
                // 按着的时候应用可能把它拿掉了。
                if let (true, Some(slot)) = (pulled, self.slot_of(key)) {
                    let mut seats = self.comings.seats().iter();
                    let seat = seats.find(|seat| seat.key == key).expect("刚数过");
                    let home = self.rect(&seat.what, cx.scale());
                    self.pulling.follow((slot, key), || home, (x, y), true, cx);
                    cx.invalidate(Change::LAYOUT | Change::ANIMATE);
                }
                Status::Handled
            }
            Event::PointerReleased { .. } => {
                let Some(grab) = self.grab.take() else {
                    return Status::Ignored;
                };
                if self.pulling.let_go(self.slot_of(grab.key), cx) {
                    cx.invalidate(Change::ANIMATE);
                }
                Status::Handled
            }
            Event::HoldCancelled => {
                let Some(grab) = self.grab.take_if(|grab| grab.pulled) else {
                    return Status::Ignored;
                };
                self.pulling.take_back(self.slot_of(grab.key), cx);
                cx.invalidate(Change::ANIMATE);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let came = self.comings.step(seconds);
        let flew = self.pulling.step(seconds);
        let mut moved = false;
        let mut running = !self.comings.is_settled() || self.pulling.is_moving();
        for spring in self.springs() {
            moved |= !spring.is_settled();
            spring.step(seconds);
            running |= !spring.is_settled();
        }
        Animation {
            change: match came || flew || moved {
                true => Change::LAYOUT,
                false => Change::NONE,
            },
            running,
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        match (self.pulling.is_possible(), &self.grab) {
            (false, _) => PointerShape::Default,
            (true, Some(_)) => PointerShape::Grabbing,
            (true, None) => PointerShape::Grab,
        }
    }
}

crate::into_element!(generic PullGrid);
