//! 两头放东西、能拖着排的一条（标题栏上窗口按钮的预览）：左头的一串贴左边、右头的一串贴右边，中间空着。
//! 按住一个横着拖：它浮起来跟着指针走，别的滑开让位；落在两头离它最近的空位上，拖过中间就归另一头。松手报
//! 从哪挪到哪，应用在回调里改顺序。
//!
//! 键盘：Tab 停在每个东西上，按 Alt+←/→ 和旁边的换，过了中间就到另一头，焦点跟着它走。
//!
//! 每个东西画在哪是一根弹簧，跟着节点走、不按第几个（应用给每个子控件一个 key）：换了顺序、开关了一个、
//! 一下全换了，旁边的都从画着的地方滑到新地方，新出现的在自己的地方淡入。条变宽变窄、换缩放时直接到位。

use std::rc::Rc;

use tondo::{PointerButton, Rect, Spring, SpringParams};

use super::reorder::{nearest, nudge, LiftCard, DRAG_THRESHOLD};
use crate::element::Element;
use crate::glow::Spot;
use crate::theme::{Corner, Theme};
use crate::tree::NodeId;
use crate::units::{fill, Axis, Constraints, Extent, Frame, Length};
use crate::widget::{newer, Animation, Change, Event, EventCx, LayoutCx, Status, Widget};

/// 条的哪一头。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarEnd {
    Start,
    End,
}

/// 一个东西在条上的位置：哪一头，那一头里从左数第几个。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarSlot {
    pub end: BarEnd,
    pub index: usize,
}

type MoveAction<S> = Rc<dyn Fn(&mut S, BarSlot, BarSlot)>;

pub struct ReorderBar<S: 'static> {
    gap: f32,
    frame: Frame,
    /// 东西的形状：悬停时外面那一圈、拖着时底下的卡片照它。
    corner: Corner,
    /// 子控件里（垫的卡片后面）前几个是左头的。
    start_count: usize,
    on_move: Option<MoveAction<S>>,
    grab: Option<Grab>,
    places: Vec<Place>,
    /// 上次排版排成什么样；还没排过是 `None`。
    laid: Option<Laid>,
    /// 卡片垫在谁底下：拖着的那个，放下后它落位、卡片淡掉的这一会儿还是它。
    carried: Option<NodeId>,
    /// 卡片浮起来了几成。
    lift: Spring,
    painted: (Vec<(i32, i32)>, i32),
}

/// 一个东西画在哪（离条的左边多远，物理像素）、淡入了几成。
struct Place {
    node: NodeId,
    x: Spring,
    shown: Spring,
}

/// 上次排版：各个东西的节点和宽，左头几个，条多宽、间隔多大（物理像素），缩放。
struct Laid {
    nodes: Vec<NodeId>,
    widths: Vec<f32>,
    start_count: usize,
    width: f32,
    gap: f32,
    scale: f32,
}

/// 按住的那一个。
#[derive(Clone, Copy, Debug)]
struct Grab {
    node: NodeId,
    /// 按下时、现在指针的横坐标（窗口里的物理像素）。
    from: f64,
    at: f64,
    /// 按下时它画在哪。
    x: f32,
    /// 挪开过手抖的距离，在拖了。
    dragging: bool,
}

/// 两头各是哪几个（子控件的序号），都从左往右。
#[derive(Clone)]
struct Lineup {
    start: Vec<usize>,
    end: Vec<usize>,
}

impl Lineup {
    fn of(laid: &Laid) -> Self {
        Self {
            start: (0..laid.start_count).collect(),
            end: (laid.start_count..laid.nodes.len()).collect(),
        }
    }

    fn side(&self, end: BarEnd) -> &Vec<usize> {
        match end {
            BarEnd::Start => &self.start,
            BarEnd::End => &self.end,
        }
    }

    fn slot(&self, item: usize) -> BarSlot {
        [BarEnd::Start, BarEnd::End]
            .into_iter()
            .find_map(|end| {
                let index = self.side(end).iter().position(|each| *each == item)?;
                Some(BarSlot { end, index })
            })
            .expect("每个东西都在一头")
    }

    fn without(&self, item: usize) -> Self {
        let mut rest = self.clone();
        rest.start.retain(|each| *each != item);
        rest.end.retain(|each| *each != item);
        rest
    }

    /// 再放一个进来有哪些空位，从左往右。
    fn openings(&self) -> impl Iterator<Item = BarSlot> + '_ {
        [BarEnd::Start, BarEnd::End]
            .into_iter()
            .flat_map(|end| (0..=self.side(end).len()).map(move |index| BarSlot { end, index }))
    }

    fn with(mut self, item: usize, slot: BarSlot) -> Self {
        match slot.end {
            BarEnd::Start => self.start.insert(slot.index, item),
            BarEnd::End => self.end.insert(slot.index, item),
        }
        self
    }

    /// 排好时各个离条的左边多远（按子控件的序号；不在里面的是 0）。
    fn positions(&self, laid: &Laid) -> Vec<f32> {
        let mut positions = vec![0.0; laid.widths.len()];
        let mut left = 0.0;
        for &item in &self.start {
            positions[item] = left;
            left += laid.widths[item] + laid.gap;
        }
        let mut right = laid.width;
        for &item in self.end.iter().rev() {
            right -= laid.widths[item];
            positions[item] = right;
            right -= laid.gap;
        }
        positions
    }
}

impl Laid {
    fn item(&self, node: NodeId) -> Option<usize> {
        self.nodes.iter().position(|each| *each == node)
    }

    /// 拖着的第 `item` 个画在哪：跟着指针，出不了条。
    fn dragged_x(&self, grab: &Grab, item: usize) -> f32 {
        (grab.x + (grab.at - grab.from) as f32)
            .clamp(0.0, (self.width - self.widths[item]).max(0.0))
    }

    /// 拖着的第 `item` 个画在 `drawn` 时该落在哪：两头的空位里，放进去时它离现在画的地方最近的那个
    /// （[`nearest`]）。拖过中间就离另一头的空位近了，归另一头。
    fn target(&self, item: usize, drawn: f32) -> BarSlot {
        let rest = Lineup::of(self).without(item);
        nearest(
            rest.openings().map(|slot| {
                let placed = rest.clone().with(item, slot).positions(self);
                (slot, placed[item])
            }),
            drawn,
        )
    }

    /// 第 `item` 个现在在哪、往左（-1）往右（1）挪一个到哪；到头了没有。
    fn beside(&self, item: usize, step: isize) -> Option<(BarSlot, BarSlot)> {
        let lineup = Lineup::of(self);
        let from = lineup.slot(item);
        let openings: Vec<BarSlot> = lineup.without(item).openings().collect();
        let at = openings.iter().position(|slot| *slot == from)?;
        Some((from, *openings.get(at.checked_add_signed(step)?)?))
    }
}

/// `reorder_bar(start, end)`：左头 `start`、右头 `end` 的一条，默认占满宽、高按最高的那个。每个子控件给一个
/// key，换了顺序才认得出谁是谁、从原来的地方滑过去。子控件自己不接按下（接了就拖不起来）。
pub fn reorder_bar<S: 'static>(
    start: Vec<Element<S>>,
    end: Vec<Element<S>>,
) -> ReorderBarElement<S> {
    ReorderBarElement {
        widget: ReorderBar {
            gap: 0.0,
            frame: Frame {
                width: fill(),
                height: Length::Hug,
            },
            corner: Corner::Control,
            start_count: start.len(),
            on_move: None,
            grab: None,
            places: Vec::new(),
            laid: None,
            carried: None,
            lift: Spring::new(0.0, SpringParams::FADE),
            painted: (Vec::new(), 0),
        },
        items: start.into_iter().chain(end).collect(),
    }
}

/// 还没交给树的 [`ReorderBar`] 和它的东西。
pub struct ReorderBarElement<S: 'static> {
    widget: ReorderBar<S>,
    items: Vec<Element<S>>,
}

impl<S: 'static> ReorderBarElement<S> {
    /// 同一头里挨着的两个隔多远（逻辑像素）。
    pub fn gap(mut self, logical: f32) -> Self {
        self.widget.gap = logical;
        self
    }

    /// 东西是什么形状（默认控件的圆角；圆钮给 [`Corner::Round`]）：它们自己有底色，悬停时外面隔开一道包一圈，
    /// 拖着时底下垫的卡片也是这个形状。
    pub fn corner(mut self, corner: Corner) -> Self {
        self.widget.corner = corner;
        self
    }

    /// 拖完松手时：从 `from` 挪到了 `to`（`to.index` 是放好以后在那一头的序号）。应用在这里改顺序。
    pub fn on_move(mut self, action: impl Fn(&mut S, BarSlot, BarSlot) + 'static) -> Self {
        self.widget.on_move = Some(Rc::new(action));
        self
    }
}

impl<S: 'static> From<ReorderBarElement<S>> for Element<S> {
    fn from(element: ReorderBarElement<S>) -> Self {
        let draggable = element.widget.on_move.is_some();
        let corner = element.widget.corner;
        // 第一个子控件是拖着时垫在底下的卡片；每个东西外面包一层 `Grip`，key 挪到它上面才对得上。
        let mut children = vec![Element::new(LiftCard { corner })];
        children.extend(element.items.into_iter().map(|mut item| {
            let key = item.key.take();
            let mut grip = Element::with_children(Grip { draggable, corner }, vec![item]);
            grip.key = key;
            grip
        }));
        Element::with_children(element.widget, children)
    }
}

impl<S: 'static> ReorderBar<S> {
    /// 指针下面是哪个东西、它现在画在哪（`x` 离条的左边多远，物理像素）。
    fn item_at(&self, x: f32) -> Option<(NodeId, f32)> {
        let laid = self.laid.as_ref()?;
        laid.nodes
            .iter()
            .zip(&laid.widths)
            .find_map(|(node, width)| {
                let drawn = self.place(*node)?.x.value() as f32;
                (drawn..drawn + width)
                    .contains(&x)
                    .then_some((*node, drawn))
            })
    }

    fn place(&self, node: NodeId) -> Option<&Place> {
        self.places.iter().find(|place| place.node == node)
    }

    /// 第 `item` 个放到 `to`。它的弹簧已经跟到了松手的地方，这里就把各个的目标换成放好以后的位置，下一帧起从画着的
    /// 地方滑过去：留到排版再定的话要晚一帧才动（动画先推、后排版）。
    fn put_down(&mut self, item: usize, to: BarSlot) {
        let laid = self.laid.as_ref().expect("拖得起来就排过");
        let settled = Lineup::of(laid).without(item).with(item, to);
        for (node, x) in laid.nodes.iter().zip(settled.positions(laid)) {
            if let Some(place) = self.places.iter_mut().find(|place| place.node == *node) {
                place.x.set_target(f64::from(x));
            }
        }
        self.lift.set_target(0.0);
    }
}

impl<S: 'static> Widget<S> for ReorderBar<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ReorderBar<S> = newer(newer_widget);
        self.gap = incoming.gap;
        self.frame = incoming.frame;
        self.corner = incoming.corner;
        self.start_count = incoming.start_count;
        self.on_move = incoming.on_move;
        // 东西可能换了顺序、多了少了：按新的一份重排。
        Change::LAYOUT
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let children = cx.children();
        let Some((&card, items)) = children.split_first() else {
            return Extent::ZERO;
        };
        let room = constraints.inside(self.frame, cx.scale()).max;
        let sizes: Vec<Extent> = items
            .iter()
            .map(|item| cx.measure(*item, Constraints::new(room.width, room.height)))
            .collect();
        let height = sizes
            .iter()
            .fold(0.0_f32, |most, size| most.max(size.height));
        let size = constraints.fit(self.frame, Extent::new(room.width, height), cx.scale());
        let laid = Laid {
            nodes: items.to_vec(),
            widths: sizes.iter().map(|size| size.width).collect(),
            start_count: self.start_count.min(items.len()),
            width: size.width,
            gap: cx.px(self.gap),
            scale: cx.scale(),
        };
        // 第一次排时都直接在；条变宽变窄、换了缩放直接到位，不飞。
        let first = self.laid.is_none();
        let relaid = self
            .laid
            .as_ref()
            .is_none_or(|last| last.width != laid.width || last.scale != laid.scale);
        if self.grab.is_some_and(|grab| laid.item(grab.node).is_none()) {
            self.grab = None;
        }
        if self.carried.is_some_and(|node| laid.item(node).is_none()) {
            self.carried = None;
        }
        self.places.retain(|place| laid.item(place.node).is_some());
        // 拖着时别的按「它落到目标上」排，让出位置；它自己跟着指针。
        let dragging = self.grab.filter(|grab| grab.dragging);
        let lineup = Lineup::of(&laid);
        let (dragged, desired) = match dragging {
            Some(grab) => {
                let item = laid.item(grab.node).expect("上面看过还在");
                let drawn = laid.dragged_x(&grab, item);
                let target = laid.target(item, drawn);
                let mut desired = lineup.without(item).with(item, target).positions(&laid);
                desired[item] = drawn;
                (Some(item), desired)
            }
            None => (None, lineup.positions(&laid)),
        };
        for (item, node) in laid.nodes.iter().enumerate() {
            let x = f64::from(desired[item]);
            match self.places.iter_mut().find(|place| place.node == *node) {
                Some(place) if relaid || dragged == Some(item) => place.x.jump_to(x),
                Some(place) => place.x.set_target(x),
                None => {
                    let mut shown = Spring::new(f64::from(u8::from(first)), SpringParams::FADE);
                    shown.set_target(1.0);
                    self.places.push(Place {
                        node: *node,
                        x: Spring::new(x, SpringParams::MOTION),
                        shown,
                    });
                }
            }
        }
        if let Some(grab) = dragging {
            self.carried = Some(grab.node);
        }
        self.lift
            .set_target(f64::from(u8::from(dragging.is_some())));
        if dragging.is_none() && self.lift.is_settled() {
            self.carried = None;
        }
        // 卡片垫着谁谁就浮在上面，到卡片淡完：先放下的话卡片盖在它上面，指针也按到卡片上。
        for (item, node) in laid.nodes.iter().enumerate() {
            let place = self.place(*node).expect("上面每个都放了");
            let (x, shown) = (place.x.value() as f32, place.shown.value() as f32);
            cx.place(*node, x, (size.height - sizes[item].height) / 2.0);
            cx.lift(*node, self.carried == Some(*node));
            cx.fade(*node, shown.clamp(0.0, 1.0));
        }
        // 让位、落位、淡入、卡片浮起是排版时才定下的，要说一声才有人推。
        let settled = |place: &Place| place.x.is_settled() && place.shown.is_settled();
        if !self.lift.is_settled() || !self.places.iter().all(settled) {
            cx.animate();
        }
        // 卡片垫在拖着的那个底下，放下以后跟着它落到新位置、淡掉。
        let carried = self
            .carried
            .and_then(|node| Some((laid.item(node)?, self.place(node)?)));
        match carried {
            Some((item, place)) => {
                let extent = sizes[item];
                cx.measure(card, Constraints::tight(extent.width, extent.height));
                cx.place(
                    card,
                    place.x.value() as f32,
                    (size.height - extent.height) / 2.0,
                );
            }
            None => {
                cx.measure(card, Constraints::tight(0.0, 0.0));
                cx.place(card, 0.0, 0.0);
            }
        }
        cx.lift(card, true);
        cx.fade(card, self.lift.value().clamp(0.0, 1.0) as f32);
        self.laid = Some(laid);
        size
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        if self.on_move.is_none() {
            return Status::Ignored;
        }
        let left = f64::from(cx.bounds().x);
        match *event {
            Event::PointerPressed {
                x,
                button: PointerButton::Primary,
                ..
            } => {
                let Some((node, drawn)) = self.item_at((x - left) as f32) else {
                    return Status::Ignored;
                };
                self.grab = Some(Grab {
                    node,
                    from: x,
                    at: x,
                    x: drawn,
                    dragging: false,
                });
                cx.capture_pointer();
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
                let laid = self.laid.as_ref().expect("按得到东西就排过");
                let item = laid.item(grab.node).expect("排版时看过还在");
                let from = Lineup::of(laid).slot(item);
                let to = laid.target(item, laid.dragged_x(&grab, item));
                self.put_down(item, to);
                if from != to {
                    let action = Rc::clone(self.on_move.as_ref().expect("开头看过有"));
                    cx.update(|app| action(app, from, to));
                }
                cx.invalidate(Change::LAYOUT | Change::ANIMATE);
                Status::Handled
            }
            Event::HoldCancelled => {
                let Some(grab) = self.grab.take_if(|grab| grab.dragging) else {
                    return Status::Ignored;
                };
                let laid = self.laid.as_ref().expect("按得到东西就排过");
                let item = laid.item(grab.node).expect("排版时看过还在");
                self.put_down(item, Lineup::of(laid).slot(item));
                cx.invalidate(Change::LAYOUT | Change::ANIMATE);
                Status::Handled
            }
            Event::Key(ref input) => {
                let (Some(step), Some(child), None) = (
                    nudge(input, Axis::Horizontal),
                    cx.focused_child(),
                    self.grab,
                ) else {
                    return Status::Ignored;
                };
                let laid = self.laid.as_ref().expect("拿得到焦点就排过");
                // 第一个子控件是卡片。
                if let Some((from, to)) = laid.beside(child - 1, step) {
                    let action = Rc::clone(self.on_move.as_ref().expect("开头看过有"));
                    cx.update(|app| action(app, from, to));
                    cx.invalidate(Change::LAYOUT | Change::ANIMATE);
                }
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let mut running = false;
        for place in &mut self.places {
            place.x.step(seconds);
            place.shown.step(seconds);
            running |= !place.x.is_settled() || !place.shown.is_settled();
        }
        self.lift.step(seconds);
        running |= !self.lift.is_settled();
        let painted = (
            self.places
                .iter()
                .map(|place| {
                    (
                        place.x.value().round() as i32,
                        (place.shown.value() * 255.0).round() as i32,
                    )
                })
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
}

/// 条上一个东西外面包的一层：悬停时窗口那一块悬停底照它的形状隔开一道包着它（它自己有底色，和按钮、单选一样），
/// 看得出能抓。
struct Grip {
    draggable: bool,
    corner: Corner,
}

impl<S: 'static> Widget<S> for Grip {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Grip = newer(newer_widget);
        self.draggable = incoming.draggable;
        self.corner = incoming.corner;
        Change::NONE
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        size
    }

    fn focusable(&self) -> bool {
        self.draggable
    }

    fn hover_spot(&self, bounds: Rect, scale: f32, theme: &Theme) -> Option<Spot> {
        let half = bounds.width.min(bounds.height) as f32 / 2.0;
        let radius = (theme.radius.of(self.corner) * scale).min(half);
        self.draggable
            .then(|| Spot::wrapping(bounds, radius, scale))
    }
}
