//! 停靠栏（窗口右边一列面板）：从上到下几格，格间的缝上下拖改两格的高；一格里一个或几个面板，几个时头上一排
//! 等宽的标签，点了换过去。能改布局时（[`Dock::on_move`]）按住面板的头拖到别的格中间是叠进去，拖到一格的上下
//! 四分之一是在那里另起一格；拖着时落点那一格亮起来，或者缝上亮一道线。只有一个面板的格子在能改布局、能关
//! 面板时才有头（名字、拖的地方、×），不能时直接是内容。
//!
//! 各格多高：先各给头加最小内容那么高，剩下的按份额分；栏矮得连最小的都放不下时平分。拖缝报的是上面那格在
//! 两格剩下的高里占几成，所以指针走多少缝就走多少，应用存下来就是两格的份额比。

use std::hash::Hash;
use std::rc::Rc;

use tondo::{accesskit, Axis, FontWeight, Painter, PointerButton, PointerShape, Rect, TextLine};

use super::list::glow::paint_drop_target;
use super::press::{hand, Pressable};
use super::reorder::DRAG_THRESHOLD;
use super::split::{grip, grip_thickness, ResizeAction};
use super::tag::{mark, MARK_WIDTH};
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::Theme;
use crate::units::{fill, Constraints, Extent, Frame};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, PaintCx, Status, Widget,
};

/// 尺寸（逻辑像素）。
const HEADER: f32 = 32.0;
/// 标签条两头、标签之间、标签上下留多少。
const STRIP_INSET: f32 = 4.0;
const TAB_GAP: f32 = 4.0;
const TAB_INSET_Y: f32 = 3.0;
/// 只有一个面板时名字离左边多远。
const TITLE_INSET: f32 = 12.0;
/// × 离头的右边多远。
const MARK_INSET: f32 = 2.0;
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

/// 一格：叠在里面的面板（名字、应用认的值）、正显示的那个、份额。
#[derive(Clone, PartialEq)]
struct Cell<T> {
    tabs: Vec<(String, T)>,
    active: T,
    portion: f32,
}

/// 一格排在哪（物理像素，离栏的顶多远）、头多高、至少多高。
#[derive(Clone, Copy, Debug)]
struct Placed {
    top: f32,
    height: f32,
    header: f32,
    least: f32,
}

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
    /// 新描述带来的各格内容，交给树以后就空了。
    contents: Vec<Element<S>>,
    on_select: Option<PanelAction<S, T>>,
    on_close: Option<PanelAction<S, T>>,
    moves: Option<(Moves<S, T>, MoveAction<S, T>)>,
    on_resize: Option<SplitAction<S>>,
    on_resized: Option<SplitAction<S>>,
    /// 上次排版各格在哪、按的缩放。
    placed: Vec<Placed>,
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
        contents: Vec::new(),
        on_select: None,
        on_close: None,
        moves: None,
        on_resize: None,
        on_resized: None,
        placed: Vec::new(),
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

    /// 各格的顶和高：先各给最小的，剩下的按份额分；剩的不够时平分。边一律取整，挨着的格子之间不漏缝。
    fn place_cells(&self, height: f32, header: f32, least_content: f32, seam: f32) -> Vec<Placed> {
        let count = self.cells.len();
        let headers: Vec<f32> = self
            .cells
            .iter()
            .map(|cell| match self.headed(cell) {
                true => header,
                false => 0.0,
            })
            .collect();
        let available = height - seam * (count - 1) as f32;
        let least: f32 = headers.iter().map(|header| header + least_content).sum();
        let spare = available - least;
        let portions: f32 = self.cells.iter().map(|cell| cell.portion).sum();
        let mut edge = 0.0;
        let mut top = 0.0;
        self.cells
            .iter()
            .zip(headers)
            .map(|(cell, header)| {
                edge += match spare > 0.0 {
                    true => header + least_content + spare * cell.portion / portions,
                    false => available / count as f32,
                };
                let bottom = edge.round();
                let placed = Placed {
                    top,
                    height: bottom - top,
                    header,
                    least: header + least_content,
                };
                top = bottom + seam;
                edge += seam;
                placed
            })
            .collect()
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
    fn from(dock: Dock<S, T>) -> Self {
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
        let change = Change::layout_if(&shape(self), &shape(&incoming));
        self.cells = incoming.cells;
        self.contents = incoming.contents;
        self.on_select = incoming.on_select;
        self.on_close = incoming.on_close;
        self.moves = incoming.moves;
        self.on_resize = incoming.on_resize;
        self.on_resized = incoming.on_resized;
        // 拖着的面板被应用拿走了（快捷键关掉）：这次拖就不算了。
        if let Some(grab) = self.grab {
            let present = self
                .cells
                .iter()
                .any(|cell| cell.tabs.iter().any(|(_, panel)| *panel == grab.panel));
            if !present {
                self.grab = None;
                self.drop = None;
            }
        }
        change
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let contents = std::mem::take(&mut self.contents);
        let mut children: Vec<Element<S>> = contents
            .into_iter()
            .zip(&self.cells)
            .map(|(content, cell)| content.key((0u8, cell.active)))
            .collect();
        for cell in self.cells.iter().filter(|cell| self.headed(cell)) {
            for (label, panel) in &cell.tabs {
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
                let head = DockTab {
                    label: label.clone(),
                    look,
                    closable: close.is_some(),
                    shaped: None,
                    pressable: Pressable::new(),
                };
                children.push(
                    Element::with_children(head, close.into_iter().collect()).key((1u8, *panel)),
                );
            }
        }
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
        self.scale = scale;
        self.placed = self.place_cells(
            own.height,
            cx.px(HEADER).round(),
            cx.px(MIN_CONTENT).round(),
            seam,
        );
        let children = cx.children();
        let count = self.cells.len();
        let heads: usize = self
            .cells
            .iter()
            .filter(|cell| self.headed(cell))
            .map(|cell| cell.tabs.len())
            .sum();
        let (contents, rest) = children.split_at(count);
        let (head_nodes, rest) = rest.split_at(heads);
        let (grips, hint) = rest.split_at(count - 1);
        for (node, cell) in contents.iter().zip(&self.placed) {
            cx.measure(*node, Constraints::tight(width, cell.height - cell.header));
            cx.place(*node, 0.0, cell.top + cell.header);
        }
        self.heads.clear();
        let mut nodes = head_nodes.iter();
        for (cell, placed) in self.cells.iter().zip(&self.placed) {
            if placed.header == 0.0 {
                continue;
            }
            let rects = head_rects(cell.tabs.len(), width, placed, scale);
            for (rect, (_, panel)) in rects.into_iter().zip(&cell.tabs) {
                let node = *nodes.next().expect("每个有头的面板一个头");
                cx.measure(
                    node,
                    Constraints::tight(rect.width as f32, rect.height as f32),
                );
                cx.place(node, rect.x as f32, rect.y as f32);
                self.heads.push((rect, *panel));
            }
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
        for cell in self.placed.iter().skip(1) {
            let y = cx.bounds.y + cell.top as i32 - seam;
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

    fn pointer_shape(&self) -> PointerShape {
        match self.grab {
            Some(Grab { dragging: true, .. }) => PointerShape::Grabbing,
            _ => PointerShape::Default,
        }
    }
}

impl<S: 'static, T: Copy + PartialEq + Hash + 'static> Dock<S, T> {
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

/// 一格头上各面板的头在哪（物理像素，离栏的左上角多远）：只有一个是整条；几个是一排等宽的标签，两头、中间、上下
/// 留一点。
fn head_rects(count: usize, width: f32, cell: &Placed, scale: f32) -> Vec<Rect> {
    if count == 1 {
        return vec![Rect::new(
            0,
            cell.top as i32,
            width as i32,
            cell.header as i32,
        )];
    }
    let px = |logical: f32| (logical * scale).round();
    let (inset, gap, inset_y) = (px(STRIP_INSET), px(TAB_GAP), px(TAB_INSET_Y));
    let each = (width - 2.0 * inset - gap * (count - 1) as f32) / count as f32;
    let (top, height) = (cell.top + inset_y, cell.header - 2.0 * inset_y);
    (0..count)
        .map(|index| {
            let left = (inset + (each + gap) * index as f32).round();
            let right = (inset + (each + gap) * index as f32 + each).round();
            Rect::new(
                left as i32,
                top as i32,
                (right - left) as i32,
                height as i32,
            )
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    /// 一格只有这一个面板：头是一整条，名字靠左。
    Title,
    /// 叠着的几个之一：显示着的那个是凸起的一块。
    Tab { active: bool },
}

/// 一个面板的头：名字、能关时后面的 ×（子控件）。按下交给栏（点了换过去、拖着换地方）。
struct DockTab {
    label: String,
    look: Look,
    /// 后面有 ×：名字让出那一头。
    closable: bool,
    /// 排好的名字和排的字号（物理像素）。
    shaped: Option<(f32, TextLine)>,
    /// 没显示的标签悬停时的淡底（浮层里自己画）。
    pressable: Pressable,
}

impl DockTab {
    /// 名字的字重：只有一个面板时是小标题的样子。
    fn weight(&self) -> FontWeight {
        match self.look {
            Look::Title => FontWeight::Semibold,
            Look::Tab { .. } => FontWeight::Medium,
        }
    }
}

impl<S: 'static> Widget<S> for DockTab {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: DockTab = newer(newer_widget);
        let mut change = Change::paint_if(&self.look, &incoming.look);
        if self.look != incoming.look {
            change |= Change::ACCESS;
        }
        if self.label != incoming.label || self.weight() != incoming.weight() {
            self.shaped = None;
            change |= Change::LAYOUT | Change::PAINT | Change::ACCESS;
        }
        change |= Change::paint_if(&self.closable, &incoming.closable);
        self.label = incoming.label;
        self.look = incoming.look;
        self.closable = incoming.closable;
        change
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let size = cx.font_px(cx.theme().text.caption);
        if self.shaped.as_ref().is_none_or(|(at, _)| *at != size) {
            let line = cx.text().line(&self.label, size, self.weight());
            self.shaped = Some((size, line));
        }
        let own = constraints.max;
        if let Some(&close) = cx.children().first() {
            let width = cx.px(MARK_WIDTH).round();
            cx.measure(close, Constraints::tight(width, own.height));
            cx.place(close, own.width - width - cx.px(MARK_INSET).round(), 0.0);
        }
        own
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        match self.look {
            Look::Tab { active: false } => Some(Spot::filling(bounds, theme.radius.control, scale)),
            Look::Tab { active: true } | Look::Title => None,
        }
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let (bounds, palette) = (cx.bounds, &cx.theme.palette);
        let radius = cx.px(cx.theme.radius.control);
        let hover = self.pressable.hover_amount();
        let color = match self.look {
            Look::Tab { active: true } => {
                painter.fill_rounded_rect(bounds, radius, palette.raised);
                palette.text
            }
            Look::Tab { active: false } => {
                if hover > 0.0 && !cx.glow_covers_hover() {
                    painter.fill_rounded_rect(bounds, radius, palette.state_layer(0.07 * hover));
                }
                palette.muted.mix(palette.text, hover)
            }
            Look::Title => palette.muted,
        };
        let Some((_, line)) = &self.shaped else {
            return;
        };
        // × 占着右边那一头，名字在剩下的地方里。
        let reserved = match self.closable {
            true => cx.px(MARK_WIDTH + MARK_INSET).round() as i32,
            false => 0,
        };
        let room = bounds.width - reserved;
        let y = bounds.y + ((bounds.height as f32 - line.height()) / 2.0).round() as i32;
        match self.look {
            Look::Title => {
                let x = bounds.x + cx.px(TITLE_INSET).round() as i32;
                line.draw_fitted(painter, cx.text, x, y, room - (x - bounds.x), color);
            }
            Look::Tab { .. } => {
                let fitted = (line.width().ceil() as i32).min(room);
                let x = bounds.x + (room - fitted) / 2;
                line.draw_fitted(painter, cx.text, x, y, fitted, color);
            }
        }
    }

    fn event(&mut self, event: &Event, _cx: &mut EventCx<'_, S>) -> Status {
        if let Event::Hovered(inside) = event {
            self.pressable.hover(*inside);
        }
        Status::Ignored
    }

    /// 只有一个面板时它是小标题，点了没有别的可换。
    fn pointer_shape(&self) -> PointerShape {
        hand(matches!(self.look, Look::Tab { .. }))
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        self.pressable.animate(seconds)
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        let mut node = accesskit::Node::new(accesskit::Role::Tab);
        node.set_label(self.label.as_str());
        if let Look::Tab { active } = self.look {
            node.set_selected(active);
        }
        Some(node)
    }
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
