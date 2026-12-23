//! 停靠栏（窗口右边一列面板）：从上到下几格，格间的缝上下拖改两格的高；一格里一个或几个面板，几个时头上一排
//! 等宽的标签，点了换过去。能改布局时（[`Dock::on_move`]）按住面板的头拖到别的格中间是叠进去，拖到一格的上下
//! 四分之一是在那里另起一格；拖着时落点那一格亮起来，或者缝上亮一道线。只有一个面板的格子在能改布局、能关
//! 面板时才有头（名字、拖的地方、×），不能时直接是内容。
//!
//! 各格多高：先各给头加最小内容那么高，剩下的按份额分；栏矮得连最小的都放不下时平分。拖缝报的是上面那格在
//! 两格剩下的高里占几成，所以指针走多少缝就走多少，应用存下来就是两格的份额比。开关一格、把面板拖成另一格时格子撑开、
//! 收起（[`super::dock_cells`]）；换标签时旧的淡掉，新的从它在标签条上的那一边挪过来。

use std::hash::Hash;
use std::rc::Rc;

use tondo::{Axis, Painter, PointerButton, Rect};

use super::chosen_block::BlockCard;
use super::dock_cell::{head_rects, DockCell, DockTab, Look, HEADER};
use super::dock_cells::{Cell, Cells, Placed, Room};
use super::list::glow::paint_drop_target;
use super::reorder::DRAG_THRESHOLD;
use super::sliding::{sliding, Shows};
use super::split::{grip, grip_thickness, ResizeAction};
use super::swap::swap;
use super::tag::mark;
use crate::element::Element;
use crate::theme::Tone;
use crate::units::{fill, Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Slot, Status, Widget,
};

/// 尺寸（逻辑像素）。
/// 每格内容至少这么高：份额和拖缝都不会把一格压得更矮。
const MIN_CONTENT: f32 = 80.0;
/// 格间的线多粗。
const SEAM: f32 = 1.0;
/// 叠进去的那一格亮起来的那块往里缩多少；缝上的线多粗、两头缩进多少。
const JOIN_INSET: f32 = 3.0;
const DROP_LINE: f32 = 2.0;
const DROP_LINE_INSET: f32 = 8.0;
/// 拖到一格的上下这么多（按格高的比例）是在它上面、下面另起一格，中间是叠进去。
const EDGE_DROP: f32 = 0.25;

/// 拖着的面板放到哪。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockDrop {
    /// 叠进第几格。
    Join(usize),
    /// 在第几个位置另起一格：0 是最上面，格数是最下面，中间的 k 是第 k-1 格和第 k 格之间。
    Gap(usize),
}

type PanelAction<S, T> = Rc<dyn Fn(&mut S, T)>;
type Moves<S, T> = Rc<dyn Fn(&S, T, DockDrop) -> bool>;
type MoveAction<S, T> = Rc<dyn Fn(&mut S, T, DockDrop)>;
type SplitAction<S> = Rc<dyn Fn(&mut S, usize, f32)>;

/// 按住的面板头。
#[derive(Clone, Copy, Debug)]
struct Grab<T> {
    panel: T,
    /// 按下的地方（窗口里的物理像素）。
    from: (f64, f64),
    /// 挪开过手抖的距离，在拖了。
    dragging: bool,
}

pub struct Dock<S: 'static, T: 'static> {
    cells: Vec<Cell<T>>,
    /// 树上的各格，连正在收起的；放进树里以后才有。
    stands: Option<Cells<T>>,
    /// 新描述带来的各格内容，交给树以后就空了。
    contents: Vec<Element<S>>,
    on_select: Option<PanelAction<S, T>>,
    on_close: Option<PanelAction<S, T>>,
    moves: Option<(Moves<S, T>, MoveAction<S, T>)>,
    on_resize: Option<SplitAction<S>>,
    on_resized: Option<SplitAction<S>>,
    /// 上次排版各格在哪（不算正在收起的）、各道缝的顶、按的缩放。
    placed: Vec<Placed>,
    seams: Vec<f32>,
    scale: f32,
    /// 上次排版各面板的头在哪（物理像素，离栏的左上角多远）。
    heads: Vec<(Rect, T)>,
    grab: Option<Grab<T>>,
    /// 拖着时的落点：放下去布局会变的那些（[`Dock::on_move`] 的 `moves`）。
    drop: Option<DockDrop>,
}

/// 停靠栏，`T` 是应用认面板的值。默认占满给它的地方，`.cell(…)` 从上往下加格子。
pub fn dock<S: 'static, T: Copy + PartialEq + Hash + 'static>() -> Dock<S, T> {
    Dock {
        cells: Vec::new(),
        stands: None,
        contents: Vec::new(),
        on_select: None,
        on_close: None,
        moves: None,
        on_resize: None,
        on_resized: None,
        placed: Vec::new(),
        seams: Vec::new(),
        scale: 1.0,
        heads: Vec::new(),
        grab: None,
        drop: None,
    }
}

impl<S: 'static, T: Copy + PartialEq + Hash + 'static> Dock<S, T> {
    /// 再往下一格：叠在里面的 `tabs`（名字、值），显示着 `active` 的 `content`，按 `portion` 和别的格分剩下的高。
    pub fn cell<L: Into<String>>(
        mut self,
        tabs: impl IntoIterator<Item = (L, T)>,
        active: T,
        portion: f32,
        content: impl Into<Element<S>>,
    ) -> Self {
        let tabs = tabs
            .into_iter()
            .map(|(label, value)| (label.into(), value))
            .collect();
        self.cells.push(Cell {
            tabs,
            active,
            portion,
        });
        self.contents.push(content.into());
        self
    }

    /// 点了一个标签（按下没拖开就松手）：换到这个面板。
    pub fn on_select(mut self, action: impl Fn(&mut S, T) + 'static) -> Self {
        self.on_select = Some(Rc::new(action));
        self
    }

    /// 点了面板头上的 ×：应用把它从栏里拿掉。给了才有 ×。
    pub fn on_close(mut self, action: impl Fn(&mut S, T) + 'static) -> Self {
        self.on_close = Some(Rc::new(action));
        self
    }

    /// 能拖着面板换地方：`moves` 说放到哪布局会变（叠回自己那格不会），只在这些地方亮出落点；放下时 `action`。
    pub fn on_move(
        mut self,
        moves: impl Fn(&S, T, DockDrop) -> bool + 'static,
        action: impl Fn(&mut S, T, DockDrop) + 'static,
    ) -> Self {
        self.moves = Some((Rc::new(moves), Rc::new(action)));
        self
    }

    /// 拖第 `upper` 格下面的缝：上面那格在两格剩下的高里占几成（0 到 1），拖着每动一下报一次。
    pub fn on_resize(mut self, action: impl Fn(&mut S, usize, f32) + 'static) -> Self {
        self.on_resize = Some(Rc::new(action));
        self
    }

    /// 拖完缝松开时最后占几成。要存下来的（写设置）在这里存，拖的半路不存。
    pub fn on_resized(mut self, action: impl Fn(&mut S, usize, f32) + 'static) -> Self {
        self.on_resized = Some(Rc::new(action));
        self
    }

    /// 这一格有没有头：叠了几个面板时总有（标签）；只有一个时，能关、能拖才有。
    fn headed(&self, cell: &Cell<T>) -> bool {
        cell.tabs.len() > 1 || self.on_close.is_some() || self.moves.is_some()
    }

    /// 窗口里 `(x, y)` 上是哪个面板的头。
    fn head_at(&self, bounds: Rect, x: f64, y: f64) -> Option<T> {
        let (x, y) = (x - f64::from(bounds.x), y - f64::from(bounds.y));
        self.heads
            .iter()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, panel)| *panel)
    }

    /// 拖到窗口里 `(x, y)` 时落在哪：出了栏的左右不算；上下出了栏算最上、最下那格的边。
    fn drop_at(&self, bounds: Rect, x: f64, y: f64) -> Option<DockDrop> {
        let (x, y) = (
            (x - f64::from(bounds.x)) as f32,
            (y - f64::from(bounds.y)) as f32,
        );
        if x < 0.0 || x >= bounds.width as f32 {
            return None;
        }
        let last = self.placed.len() - 1;
        let index = self
            .placed
            .iter()
            .position(|cell| y < cell.top + cell.height)
            .unwrap_or(last);
        let cell = self.placed[index];
        let fraction = (y - cell.top) / cell.height;
        Some(match fraction {
            low if low < EDGE_DROP => DockDrop::Gap(index),
            high if high > 1.0 - EDGE_DROP => DockDrop::Gap(index + 1),
            _ => DockDrop::Join(index),
        })
    }

    /// 描述里的各格和它们有没有头。
    fn described(&self) -> Vec<(Cell<T>, bool)> {
        let headed = |cell: &Cell<T>| (cell.clone(), self.headed(cell));
        self.cells.iter().map(headed).collect()
    }

    /// 一格：显示着的面板 `content`，上面是各面板的头。
    fn cell_element(&self, cell: &Cell<T>, headed: bool, content: Element<S>) -> Element<S> {
        let active = cell
            .tabs
            .iter()
            .position(|(_, panel)| *panel == cell.active);
        let active = active.expect("显示着的是叠在里面的一个");
        let content = swap(content.key(cell.active)).in_row(active);
        let mut children = vec![content.into()];
        if headed {
            children.push(Element::new(BlockCard(Tone::High)));
        }
        for (label, panel) in cell.tabs.iter().filter(|_| headed) {
            let look = match cell.tabs.len() {
                1 => Look::Title,
                _ => Look::Tab {
                    active: *panel == cell.active,
                },
            };
            let close = self.on_close.clone().map(|close| {
                let panel = *panel;
                mark(label.clone(), Rc::new(move |app: &mut S| close(app, panel)))
            });
            let head = DockTab::new(label.clone(), look, close.is_some());
            let head = Element::with_children(head, close.into_iter().collect());
            children.push(head.key(panel));
        }
        Element::with_children(DockCell::new(active), children)
    }

    /// 第 `upper` 格下面的缝，按上次排好的两格：两格剩下的高（逻辑像素）里上面那格占几成就是拖着报的。剩下的是
    /// 0（栏太矮）时拖不动。
    fn seam_grip(&self, upper: usize) -> Element<S> {
        let (above, below) = (self.placed[upper], self.placed[upper + 1]);
        let logical = |px: f32| px / self.scale;
        let room = logical(above.height + below.height - above.least - below.least);
        let least = logical(above.least);
        let report = |action: &Option<SplitAction<S>>| {
            action.clone().filter(|_| room > 0.0).map(|action| {
                Rc::new(move |app: &mut S, height: f32| action(app, upper, (height - least) / room))
                    as ResizeAction<S>
            })
        };
        grip(
            Axis::Vertical,
            (logical(above.height), least),
            (logical(below.height), logical(below.least)),
            logical(seam_px(self.scale)),
            report(&self.on_resize),
            report(&self.on_resized),
        )
    }

    /// 落点亮成什么样。
    fn hint_look(&self) -> DropHint {
        match self.drop {
            None => DropHint::Hidden,
            Some(DockDrop::Join(_)) => DropHint::Cell,
            Some(DockDrop::Gap(_)) => DropHint::Line,
        }
    }

    /// 落点亮在哪（物理像素，离栏的左上角多远）：叠进去是那一格往里缩一点，另起一格是缝上的一道线。
    fn drop_hint(&self, drop: DockDrop, width: f32) -> Rect {
        let (scale, seam) = (self.scale, seam_px(self.scale));
        match drop {
            DockDrop::Join(index) => {
                let cell = self.placed[index];
                let inset = (JOIN_INSET * scale).round();
                Rect::new(
                    inset as i32,
                    (cell.top + inset) as i32,
                    (width - 2.0 * inset) as i32,
                    (cell.height - 2.0 * inset) as i32,
                )
            }
            DockDrop::Gap(position) => {
                let bottom = self
                    .placed
                    .last()
                    .map_or(0.0, |cell| cell.top + cell.height);
                let middle = match self.placed.get(position) {
                    Some(_) if position == 0 => 0.0,
                    Some(cell) => cell.top - seam / 2.0,
                    None => bottom,
                };
                let thickness = (DROP_LINE * scale).round();
                let inset = (DROP_LINE_INSET * scale).round();
                // 最上、最下那条贴着栏的边，整条画在栏里。
                let top = (middle - thickness / 2.0).clamp(0.0, bottom - thickness);
                Rect::new(
                    inset as i32,
                    top.round() as i32,
                    (width - 2.0 * inset) as i32,
                    thickness as i32,
                )
            }
        }
    }
}

impl<S: 'static, T: Copy + PartialEq + Hash + 'static> From<Dock<S, T>> for Element<S> {
    fn from(mut dock: Dock<S, T>) -> Self {
        dock.stands = Some(Cells::here(dock.described()));
        Element::new(dock)
    }
}

impl<S: 'static, T: Copy + PartialEq + Hash + 'static> Widget<S> for Dock<S, T> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Dock<S, T> = newer(newer_widget);
        let shape = |dock: &Dock<S, T>| {
            (
                dock.cells.clone(),
                dock.on_close.is_some(),
                dock.moves.is_some(),
            )
        };
        let mut change = Change::layout_if(&shape(self), &shape(&incoming));
        self.cells = incoming.cells;
        self.contents = incoming.contents;
        self.on_select = incoming.on_select;
        self.on_close = incoming.on_close;
        self.moves = incoming.moves;
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        let described = self.described();
        if self.stands_mut().turn_to(described) {
            change |= Change::ANIMATE;
        }
        // 拖着的面板被应用拿走了（快捷键关掉）：这次拖就不算了。
        if let Some(grab) = self.grab {
            let present = self.cells.iter().any(|cell| cell.holds(&grab.panel));
            if !present {
                self.grab = None;
                self.drop = None;
            }
        }
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let mut contents = std::mem::take(&mut self.contents).into_iter();
        let stands = self.stands.as_ref().expect("进了树就有");
        let mut children: Vec<Element<S>> = stands
            .seats()
            .map(|(key, stand)| {
                let cell = stand.map(|stand| {
                    let content = contents.next().expect("每格一份内容");
                    self.cell_element(&stand.cell, stand.headed, content)
                });
                sliding(Axis::Vertical, Shows::Head, cell).key(key)
            })
            .collect();
        // 缝按上次排好的各格多高给：格子没变时不重排，给空的就拖不动了。多了少了一格时会重排，排版时换成新的。
        let laid = self.placed.len() == self.cells.len();
        for upper in 1..self.cells.len() {
            children.push(match laid {
                true => self.seam_grip(upper - 1),
                false => grip(Axis::Vertical, (0.0, 0.0), (0.0, 0.0), 0.0, None, None),
            });
        }
        // 拖着时来了新描述（后台任务的进度）：落点照样亮着。
        children.push(Element::new(self.hint_look()));
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        Frame {
            width: fill(),
            height: fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let scale = cx.scale();
        let own = constraints.inside(self.frame(), scale).max;
        let width = own.width;
        let seam = seam_px(scale);
        let room = Room {
            height: own.height,
            header: cx.px(HEADER).round(),
            least_content: cx.px(MIN_CONTENT).round(),
            seam,
        };
        self.scale = scale;
        let mut children = cx.children();
        // 后面是各道缝和落点，一共和格子一样多。
        let rest = children.split_off(children.len() - self.cells.len());
        if let Some(kept) = self.stands_mut().drop_gone() {
            children = kept.into_iter().map(|index| children[index]).collect();
            let kept = children.iter().chain(&rest);
            cx.set_children(kept.copied().map(Slot::Keep).collect());
        }
        let (grips, hint) = rest.split_at(self.cells.len() - 1);
        let stands = self.stands.as_ref().expect("进了树就有");
        let placed = stands.placed(room);
        let tops = placed.iter().skip(1).map(|(cell, _)| cell.top);
        self.seams = tops.map(|top| top - seam).collect();
        self.placed.clear();
        self.heads.clear();
        let cells = children.iter().zip(placed).zip(stands.seats());
        for ((node, (cell, whole)), (_, stand)) in cells {
            let slot = Constraints {
                min: Extent::new(width, cell.height),
                max: Extent::new(width, whole),
            };
            cx.measure(*node, slot);
            cx.place(*node, 0.0, cell.top);
            let Some(stand) = stand else {
                continue;
            };
            self.placed.push(cell);
            let tabs = stand.cell.tabs.iter().filter(|_| stand.headed);
            let rects = head_rects(stand.cell.tabs.len(), width, cell.header, scale);
            self.heads.extend(tabs.zip(rects).map(|((_, panel), rect)| {
                let rect = Rect::new(rect.x, rect.y + cell.top as i32, rect.width, rect.height);
                (rect, *panel)
            }));
        }
        let thickness = grip_thickness(seam, scale);
        for (upper, node) in grips.iter().enumerate() {
            let node = cx.update_child(*node, self.seam_grip(upper));
            let below = self.placed[upper + 1].top;
            cx.measure(node, Constraints::tight(width, thickness));
            cx.place(node, 0.0, (below - seam / 2.0 - thickness / 2.0).round());
        }
        let rect = match self.drop {
            Some(drop) => self.drop_hint(drop, width),
            None => Rect::new(0, 0, 0, 0),
        };
        let node = cx.update_child(hint[0], Element::new(self.hint_look()));
        cx.measure(
            node,
            Constraints::tight(rect.width as f32, rect.height as f32),
        );
        cx.place(node, rect.x as f32, rect.y as f32);
        own
    }

    /// 格间的线。
    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let seam = seam_px(cx.scale) as i32;
        let color = cx.theme.palette.outline;
        for top in &self.seams {
            let y = cx.bounds.y + *top as i32;
            painter.fill_rect(Rect::new(cx.bounds.x, y, cx.bounds.width, seam), color);
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match *event {
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                let Some(panel) = self.head_at(cx.bounds(), x, y) else {
                    return Status::Ignored;
                };
                match &self.moves {
                    Some(_) => {
                        self.grab = Some(Grab {
                            panel,
                            from: (x, y),
                            dragging: false,
                        });
                        cx.capture_pointer();
                    }
                    None => self.select(panel, cx),
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                let Some(grab) = &mut self.grab else {
                    return Status::Ignored;
                };
                let reach = DRAG_THRESHOLD * f64::from(cx.scale());
                grab.dragging |=
                    (x - grab.from.0).abs() >= reach || (y - grab.from.1).abs() >= reach;
                if !grab.dragging {
                    return Status::Handled;
                }
                let panel = grab.panel;
                let (moves, _) = self.moves.clone().expect("按住时就有");
                let drop = self
                    .drop_at(cx.bounds(), x, y)
                    .filter(|target| moves(cx.app(), panel, *target));
                if drop != self.drop {
                    self.drop = drop;
                    cx.invalidate(Change::LAYOUT);
                }
                Status::Handled
            }
            Event::PointerReleased {
                button: PointerButton::Primary,
                ..
            } => {
                let Some(grab) = self.grab.take() else {
                    return Status::Ignored;
                };
                match (grab.dragging, self.drop.take()) {
                    (false, _) => self.select(grab.panel, cx),
                    (true, Some(target)) => {
                        let (_, action) = self.moves.clone().expect("按住时就有");
                        cx.update(move |app| action(app, grab.panel, target));
                    }
                    // 拖出了栏、或者放回原处：不算。
                    (true, None) => {}
                }
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let stands = self.stands_mut();
        let change = match stands.step(seconds) {
            true => Change::LAYOUT | Change::PAINT,
            false => Change::NONE,
        };
        Animation {
            change,
            running: !stands.is_settled(),
            ..Animation::IDLE
        }
    }
}

impl<S: 'static, T: Copy + PartialEq + Hash + 'static> Dock<S, T> {
    fn stands_mut(&mut self) -> &mut Cells<T> {
        self.stands.as_mut().expect("进了树就有")
    }

    fn select(&self, panel: T, cx: &mut EventCx<'_, S>) {
        if let Some(action) = self.on_select.clone() {
            cx.update(move |app| action(app, panel));
        }
    }
}

/// 格间的线多粗（物理像素）：再小的缩放也有一像素。
fn seam_px(scale: f32) -> f32 {
    (SEAM * scale).round().max(1.0)
}

/// 拖着时落点亮在哪：叠进去的那一格是强调色的淡底加一圈边，另起一格是缝上一道强调色的线。
#[derive(Clone, Copy, Debug, PartialEq)]
enum DropHint {
    /// 不在拖，或者拖到的地方放下去布局不变：排成空的一块。
    Hidden,
    Cell,
    Line,
}

impl<S: 'static> Widget<S> for DropHint {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: DropHint = newer(newer_widget);
        let change = Change::paint_if(self, &incoming);
        *self = incoming;
        change
    }

    fn layout(&mut self, _cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        constraints.max
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let bounds = cx.bounds;
        match self {
            DropHint::Hidden => {}
            DropHint::Cell => {
                paint_drop_target(painter, cx, bounds, cx.px(cx.theme.radius.panel), 1.0);
            }
            DropHint::Line => {
                let radius = bounds.height as f32 / 2.0;
                painter.fill_rounded_rect(bounds, radius, cx.theme.palette.accent);
            }
        }
    }
}
