//! 能拖着换顺序的一排（标签条）：按下一个就选上它，按住横着拖开它浮起来跟着指针走，别的滑开让出位置；松手报从
//! 第几个挪到第几个，应用在回调里改顺序，下一份描述就是新顺序，各个从松手时画的地方滑到新位置。中键按在一个上
//! 单独报（关掉这个标签）。里面自己接按下的（关闭按钮）照常点，从那里拖不起来。各个多宽和一排（[`crate::row`]）
//! 一样分：按内容的按内容，占满的分剩下的。

use std::rc::Rc;

use tondo::{accesskit, PointerButton, PointerShape, Rect, Spring, SpringParams};

use super::layout::measure_line;
use super::reorder::{nearest, LiftCard, DRAG_THRESHOLD};
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::{Corner, Theme};
use crate::units::{fill, Axis, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, Pressed, Status, Widget,
};

type IndexAction<S> = Rc<dyn Fn(&mut S, usize)>;
type MoveAction<S> = Rc<dyn Fn(&mut S, usize, usize)>;

pub struct ReorderRow<S: 'static> {
    gap: f32,
    frame: Frame,
    on_select: Option<IndexAction<S>>,
    on_middle_press: Option<IndexAction<S>>,
    on_move: Option<MoveAction<S>>,
    grab: Option<Grab>,
    /// 每个画在离排好的位置多远（物理像素）：让位、放下时顺着滑。
    shifts: Vec<Spring>,
    /// 上次排版每个的左边和宽、间隔（物理像素，离自己的左边多远）。
    slots: Vec<(f32, f32)>,
    gap_px: f32,
    /// 卡片垫在第几个底下：拖着的那个，放下后它落位、卡片淡掉的这一会儿还是它。
    carried: Option<usize>,
    /// 卡片浮起来了几成。
    lift: Spring,
    painted: (Vec<i32>, i32),
}

/// 按住的那一个。
#[derive(Clone, Copy, Debug)]
struct Grab {
    index: usize,
    /// 按下时、现在指针的横坐标（窗口里的物理像素）。
    from: f64,
    at: f64,
    /// 挪开过手抖的距离，在拖了。
    dragging: bool,
}

/// `reorder_row(tabs)`：能拖着换顺序的一排，默认占满宽，间隔 `gap`（`.gap(…)` 改）。每个子控件给一个 key，
/// 换了顺序才认得出谁是谁。
pub fn reorder_row<S: 'static>(tabs: Vec<Element<S>>) -> ReorderRowElement<S> {
    ReorderRowElement {
        widget: ReorderRow {
            gap: 0.0,
            frame: Frame {
                width: fill(),
                height: Length::Hug,
            },
            on_select: None,
            on_middle_press: None,
            on_move: None,
            grab: None,
            shifts: Vec::new(),
            slots: Vec::new(),
            gap_px: 0.0,
            carried: None,
            lift: Spring::new(0.0, SpringParams::FADE),
            painted: (Vec::new(), 0),
        },
        tabs,
    }
}

/// 还没交给树的 [`ReorderRow`] 和它的各个。
pub struct ReorderRowElement<S: 'static> {
    widget: ReorderRow<S>,
    tabs: Vec<Element<S>>,
}

impl<S: 'static> ReorderRowElement<S> {
    pub fn gap(mut self, logical: f32) -> Self {
        self.widget.gap = logical;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.widget.frame.width = width.into();
        self
    }

    /// 按下第几个（不等松开，也不等拖没拖），或者键盘焦点在它上面按了空格、回车。
    pub fn on_select(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.widget.on_select = Some(Rc::new(action));
        self
    }

    /// 中键按在第几个上：不算选上它。
    pub fn on_middle_press(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.widget.on_middle_press = Some(Rc::new(action));
        self
    }

    /// 拖完松手时：第 `from` 个挪到了第 `to` 个位置（`to` 是挪好以后的序号）。应用在这里改顺序。
    pub fn on_move(mut self, action: impl Fn(&mut S, usize, usize) + 'static) -> Self {
        self.widget.on_move = Some(Rc::new(action));
        self
    }
}

impl<S: 'static> From<ReorderRowElement<S>> for Element<S> {
    fn from(element: ReorderRowElement<S>) -> Self {
        let select = element.widget.on_select.clone();
        // 第一个子控件是拖着时垫在底下的卡片；每个外面包一层 `Tab`，key 挪到它上面才对得上。
        let mut children = vec![Element::new(LiftCard {
            corner: Corner::Control,
        })];
        children.extend(
            element
                .tabs
                .into_iter()
                .enumerate()
                .map(|(index, mut tab)| {
                    let key = tab.key.take();
                    let mut wrapped = Element::new(Tab {
                        index,
                        select: select.clone(),
                        content: Some(tab),
                        content_frame: Frame::default(),
                    });
                    wrapped.key = key;
                    wrapped
                }),
        );
        Element::with_children(element.widget, children)
    }
}

impl<S: 'static> ReorderRow<S> {
    /// 指针下面是第几个（`x` 离自己的左边多远，物理像素）：按画着的地方找。
    fn tab_at(&self, x: f32) -> Option<usize> {
        self.slots
            .iter()
            .zip(&self.shifts)
            .position(|((left, width), shift)| {
                let drawn = left + shift.value() as f32;
                (drawn..drawn + width).contains(&x)
            })
    }

    /// 拖着的那个离排好的位置多远（物理像素）：跟着指针，出不了这一排。
    fn dragged_offset(&self, grab: &Grab) -> f32 {
        let (left, width) = self.slots[grab.index];
        let right = self.slots.last().map_or(0.0, |(left, width)| left + width);
        ((grab.at - grab.from) as f32).clamp(-left, right - left - width)
    }

    /// 拖着的那个现在该落在第几个位置：放到第几个时它的左边离现在画的地方最近（[`nearest`]）。
    fn target(&self, grab: &Grab) -> usize {
        let drawn = self.slots[grab.index].0 + self.dragged_offset(grab);
        let mut left = 0.0;
        let mut slots = vec![(0, left)];
        let rest = self
            .slots
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != grab.index);
        for (position, (_, (_, width))) in rest.enumerate() {
            left += width + self.gap_px;
            slots.push((position + 1, left));
        }
        nearest(slots, drawn)
    }

    /// 拖着第 `dragged` 个、它要落在 `target` 时，第 `index` 个该让开多远。
    fn yield_distance(&self, dragged: usize, target: usize, index: usize) -> f32 {
        let step = self.slots[dragged].1 + self.gap_px;
        if dragged < target && (dragged + 1..=target).contains(&index) {
            -step
        } else if target < dragged && (target..dragged).contains(&index) {
            step
        } else {
            0.0
        }
    }

    /// 松手、应用把第 `from` 个挪到了 `to`：各个的位移换成按新顺序算，从现在画的地方滑到新位置。
    fn settle_moved(&mut self, from: usize, to: usize, dragged: f32) {
        let mut widths: Vec<f32> = self.slots.iter().map(|(_, width)| *width).collect();
        let mut drawn: Vec<f32> = self
            .slots
            .iter()
            .zip(&self.shifts)
            .map(|((left, _), shift)| left + shift.value() as f32)
            .collect();
        drawn[from] = self.slots[from].0 + dragged;
        let width = widths.remove(from);
        widths.insert(to, width);
        let left = drawn.remove(from);
        drawn.insert(to, left);
        let mut natural = 0.0;
        for (index, width) in widths.iter().enumerate() {
            let mut shift = Spring::new(f64::from(drawn[index] - natural), SpringParams::MOTION);
            shift.set_target(0.0);
            self.shifts[index] = shift;
            self.slots[index] = (natural, *width);
            natural += width + self.gap_px;
        }
    }
}

impl<S: 'static> Widget<S> for ReorderRow<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ReorderRow<S> = newer(newer_widget);
        let change = Change::layout_if(&(self.gap, self.frame), &(incoming.gap, incoming.frame));
        self.gap = incoming.gap;
        self.frame = incoming.frame;
        self.on_select = incoming.on_select;
        self.on_middle_press = incoming.on_middle_press;
        self.on_move = incoming.on_move;
        // 可能多了少了：按新的一份重排。
        change | Change::LAYOUT
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let children = cx.children();
        let Some((&card, tabs)) = children.split_first() else {
            return Extent::ZERO;
        };
        let room = constraints.inside(self.frame, cx.scale()).max;
        let gap = cx.px(self.gap);
        self.gap_px = gap;
        let gaps = gap * tabs.len().saturating_sub(1) as f32;
        let sizes = measure_line(cx, tabs, Axis::Horizontal, room.width - gaps, room.height);
        let height = sizes
            .iter()
            .fold(0.0_f32, |most, size| most.max(size.height));
        let mut left = 0.0;
        self.slots.clear();
        for size in &sizes {
            self.slots.push((left, size.width));
            left += size.width + gap;
        }
        let width = (left - gap).max(0.0);
        self.shifts
            .resize(tabs.len(), Spring::new(0.0, SpringParams::MOTION));
        if self.grab.is_some_and(|grab| grab.index >= tabs.len()) {
            self.grab = None;
        }
        if self.carried.is_some_and(|index| index >= tabs.len()) {
            self.carried = None;
        }
        let dragging = self.grab.filter(|grab| grab.dragging);
        if let Some(grab) = dragging {
            self.carried = Some(grab.index);
            let target = self.target(&grab);
            for index in 0..tabs.len() {
                let distance = self.yield_distance(grab.index, target, index);
                self.shifts[index].set_target(f64::from(distance));
            }
        }
        self.lift
            .set_target(f64::from(u8::from(dragging.is_some())));
        if dragging.is_none() && self.lift.is_settled() {
            self.carried = None;
        }
        // 卡片垫着谁谁就浮在上面，到卡片淡完：先放下的话卡片盖在它上面，指针也按到卡片上。
        let offset_of = |row: &Self, index: usize| match dragging {
            Some(grab) if grab.index == index => row.dragged_offset(&grab),
            _ => row.shifts[index].value() as f32,
        };
        for (index, tab) in tabs.iter().enumerate() {
            let y = (height - sizes[index].height) / 2.0;
            cx.place(*tab, self.slots[index].0 + offset_of(self, index), y);
            cx.lift(*tab, self.carried == Some(index));
        }
        // 让位、落位、卡片浮起是排版时才定下的，要说一声才有人推。
        if !self.lift.is_settled() || self.shifts.iter().any(|shift| !shift.is_settled()) {
            cx.animate();
        }
        match self.carried {
            Some(index) => {
                let size = sizes[index];
                cx.measure(card, Constraints::tight(size.width, size.height));
                cx.place(
                    card,
                    self.slots[index].0 + offset_of(self, index),
                    (height - size.height) / 2.0,
                );
            }
            None => {
                cx.measure(card, Constraints::tight(0.0, 0.0));
                cx.place(card, 0.0, 0.0);
            }
        }
        cx.lift(card, true);
        cx.fade(card, self.lift.value().clamp(0.0, 1.0) as f32);
        constraints.fit(self.frame, Extent::new(width, height), cx.scale())
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let left = f64::from(cx.bounds().x);
        match *event {
            Event::PointerPressed {
                x,
                button: PointerButton::Middle,
                ..
            } => {
                let (Some(index), Some(action)) =
                    (self.tab_at((x - left) as f32), self.on_middle_press.clone())
                else {
                    return Status::Ignored;
                };
                cx.update(|app| action(app, index));
                Status::Handled
            }
            Event::PointerPressed {
                x,
                button: PointerButton::Primary,
                ..
            } => {
                let Some(index) = self.tab_at((x - left) as f32) else {
                    return Status::Ignored;
                };
                if let Some(action) = self.on_select.clone() {
                    cx.update(|app| action(app, index));
                }
                if self.on_move.is_some() {
                    self.grab = Some(Grab {
                        index,
                        from: x,
                        at: x,
                        dragging: false,
                    });
                    cx.capture_pointer();
                }
                Status::Handled
            }
            Event::PointerMoved { x, .. } => {
                let Some(grab) = &mut self.grab else {
                    return Status::Ignored;
                };
                grab.at = x;
                if !grab.dragging && (x - grab.from).abs() >= DRAG_THRESHOLD * f64::from(cx.scale())
                {
                    grab.dragging = true;
                }
                if grab.dragging {
                    cx.invalidate(Change::LAYOUT);
                }
                Status::Handled
            }
            Event::PointerReleased { .. } => {
                let Some(grab) = self.grab.take() else {
                    return Status::Ignored;
                };
                if !grab.dragging {
                    return Status::Handled;
                }
                let target = self.target(&grab);
                let dragged = self.dragged_offset(&grab);
                self.carried = Some(target);
                if target == grab.index {
                    // 没挪位置：回原处。
                    let mut shift = Spring::new(f64::from(dragged), SpringParams::MOTION);
                    shift.set_target(0.0);
                    self.shifts[grab.index] = shift;
                } else {
                    self.settle_moved(grab.index, target, dragged);
                    let action = Rc::clone(self.on_move.as_ref().expect("按住时看过有"));
                    cx.update(|app| action(app, grab.index, target));
                }
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let mut running = false;
        for shift in &mut self.shifts {
            shift.step(seconds);
            running |= !shift.is_settled();
        }
        self.lift.step(seconds);
        running |= !self.lift.is_settled();
        let painted = (
            self.shifts
                .iter()
                .map(|shift| shift.value().round() as i32)
                .collect(),
            (self.lift.value() * 255.0).round() as i32,
        );
        let change = Change::layout_if(&self.painted, &painted);
        self.painted = painted;
        Animation {
            change,
            running,
            ..Animation::IDLE
        }
    }

    fn pointer_shape(&self) -> PointerShape {
        match self.grab {
            Some(grab) if grab.dragging => PointerShape::Grabbing,
            _ => PointerShape::Default,
        }
    }
}

/// 一排里的一个：悬停时垫上窗口那一块悬停底，键盘焦点能停在上面、按空格回车选上它，读屏软件看到的是一个标签。
/// 按下、拖由外面那一排认。
struct Tab<S: 'static> {
    index: usize,
    select: Option<IndexAction<S>>,
    /// 新描述带来的内容，交给树以后就空了。
    content: Option<Element<S>>,
    content_frame: Frame,
}

impl<S: 'static> Widget<S> for Tab<S> {
    /// 只摆内容，悬停底由窗口那一块画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Tab<S> = newer(newer_widget);
        self.index = incoming.index;
        self.select = incoming.select;
        self.content = incoming.content;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let content = self.content.take().expect("每份新描述都带着内容");
        self.content_frame = content.widget.frame();
        Children::New(vec![content])
    }

    fn frame(&self) -> Frame {
        self.content_frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        size
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        self.select
            .as_ref()
            .map(|_| Spot::filling(bounds, theme.radius.control, scale))
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match (event, self.select.clone()) {
            (Event::Activate(Pressed::Itself), Some(select)) => {
                let index = self.index;
                cx.update(move |app| select(app, index));
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        self.select.is_some()
    }

    fn accessibility(&self, _cx: &AccessCx<'_, S>) -> Option<accesskit::Node> {
        self.select.as_ref()?;
        let mut node = accesskit::Node::new(accesskit::Role::Tab);
        node.add_action(accesskit::Action::Click);
        Some(node)
    }
}
