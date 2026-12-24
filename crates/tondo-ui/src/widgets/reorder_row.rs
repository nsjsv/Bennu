//! 能拖着换顺序的一排（标签条）：按下一个就选上它，按住横着拖开它浮起来跟着指针走，别的滑开让出位置；松手报从
//! 第几个挪到第几个，应用在回调里改顺序，下一份描述就是新顺序，各个从松手时画的地方滑到新位置。中键按在一个上
//! 单独报（关掉这个标签）。往上、往下拉出这一排的离开原位跟着指针走（[`super::pulled_tab`]）。里面自己接按下的（关闭按钮）照常点，从那里拖不起来。各个多宽和一排（[`crate::row`]）
//! 一样分：按内容的按内容，占满的分剩下的；放不下时一起缩到 `.least(…)`，还放不下就横着滚（触控板横着滑、按着
//! Shift 转滚轮），选着的那个一直滚到看得见。滚轮上下转是换到前一个、后一个。多了一个从零撑开、少了一个收到零，旁边的
//! 一路让（[`Comings`]）。

use std::rc::Rc;

use tondo::{accesskit, PointerButton, PointerShape, Rect, ScrollDelta};

use super::chosen_block::{BlockCard, ChosenBlock};
use super::comings::Comings;
use super::press::hand;
use super::pulled_tab::{Flight, FlightLook, PulledTab};
use super::reorder::LiftCard;
use super::scroll::WHEEL_STEP;
use super::scroller::Scroller;
use super::slide::{Released, Slide};
use super::sliding::{sliding, Shows};
use super::squeeze::allocate;
use crate::element::{hash_key, Element, Key};
use crate::glow::Spot;
use crate::theme::{Corner, Theme, Tone};
use crate::tree::NodeId;
use crate::units::{fill, Axis, Constraints, Extent, Frame, Length};
use crate::widget::{
    newer, AccessCx, Animation, Change, Children, Event, EventCx, LayoutCx, Overflow, Pressed,
    Slot, Status, Widget,
};

pub use super::pulled_tab::Landing;

type IndexAction<S> = Rc<dyn Fn(&mut S, usize)>;
type PullAction<S> = Rc<dyn Fn(&mut S, usize, Pull) -> Landing>;
type PulledLook<S> = Rc<dyn Fn(&S, usize) -> Element<S>>;
type MoveAction<S> = Rc<dyn Fn(&mut S, usize, usize)>;

/// 离这一排的上下边这么远（逻辑像素）算拉了出去：横着排的时候手歪一点不算。
const PULL_DISTANCE: f64 = 16.0;

/// 按住的那个拉到了这一排外面。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pull {
    /// 指针在窗口的哪（逻辑像素）。
    At(f32, f32),
    /// 又拉回这一排：接着排顺序。
    Back,
    /// 在外面松了手；顺序没变。
    Dropped,
}

pub struct ReorderRow<S: 'static> {
    /// 新描述带来的各个和它们的 key，交给树以后就空了。
    tabs: Vec<(Key, Element<S>)>,
    comings: Comings<()>,
    gap: f32,
    frame: Frame,
    on_select: Option<IndexAction<S>>,
    on_middle_press: Option<IndexAction<S>>,
    on_move: Option<MoveAction<S>>,
    on_pull: Option<(PulledLook<S>, PullAction<S>)>,
    /// 拉在外面、正飞回来、被别处收下正淡掉的那个；上次排版画成什么样。
    flight: Option<Flight>,
    flown: Option<FlightLook>,
    slide: Slide,
    /// 放不下时最窄缩到多宽（逻辑像素）。
    least: f32,
    selected: Option<usize>,
    block: ChosenBlock,
    across: Scroller,
    /// 上次滚到看得见的是第几个、一共几个、这一排多宽：哪样变了就再露出来一次，用户自己横着滚开的不动。
    revealed: Option<(usize, usize, i32)>,
    /// 滚轮上下转攒下的，满一格换一个。
    turned: f64,
}

/// `reorder_row(tabs)`：能拖着换顺序的一排，默认占满宽，间隔 `gap`（`.gap(…)` 改）。每个子控件给一个 key，
/// 换了顺序才认得出谁是谁。
pub fn reorder_row<S: 'static>(tabs: Vec<Element<S>>) -> ReorderRow<S> {
    let keyed = |(index, tab): (usize, Element<S>)| {
        let key = tab.key.unwrap_or_else(|| hash_key(&index));
        (key, tab)
    };
    let tabs: Vec<(Key, Element<S>)> = tabs.into_iter().enumerate().map(keyed).collect();
    ReorderRow {
        comings: Comings::here(tabs.iter().map(|(key, _)| (*key, ()))),
        tabs,
        gap: 0.0,
        frame: Frame {
            width: fill(),
            height: Length::Hug,
        },
        on_select: None,
        on_middle_press: None,
        on_move: None,
        on_pull: None,
        flight: None,
        flown: None,
        slide: Slide::new(),
        least: 0.0,
        selected: None,
        block: ChosenBlock::new(),
        across: Scroller::new(Axis::Horizontal),
        revealed: None,
        turned: 0.0,
    }
}

impl<S: 'static> ReorderRow<S> {
    pub fn gap(mut self, logical: f32) -> Self {
        self.gap = logical;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.frame.width = width.into();
        self
    }

    /// 放不下时各个最窄缩到多宽（本来就窄的不动），缩到底还放不下就横着滚。
    pub fn least(mut self, logical: f32) -> Self {
        self.least = logical;
        self
    }

    /// 选着第几个：它底下垫着一块，换了就滑过去；滚到看得见，滚轮上下转从它换到前一个、后一个。
    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index;
        self
    }

    /// 按下第几个（不等松开，也不等拖没拖），或者键盘焦点在它上面按了空格、回车。
    pub fn on_select(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.on_select = Some(Rc::new(action));
        self
    }

    /// 中键按在第几个上：不算选上它。
    pub fn on_middle_press(mut self, action: impl Fn(&mut S, usize) + 'static) -> Self {
        self.on_middle_press = Some(Rc::new(action));
        self
    }

    /// 拖完松手时：第 `from` 个挪到了第 `to` 个位置（`to` 是挪好以后的序号）。应用在这里改顺序。
    pub fn on_move(mut self, action: impl Fn(&mut S, usize, usize) + 'static) -> Self {
        self.on_move = Some(Rc::new(action));
        self
    }

    /// 按住第几个往上、往下拉出了这一排（标签拉到窗格边上分屏）：它离开原位跟着指针走，长得像 `look` 给的那样（和它在
    /// 这一排里一样，回来时才接得上）。指针每挪一下、拉回来、松手都报，返回这时松手有没有地方收它：没有就飞回原位。
    pub fn on_pull(
        mut self,
        look: impl Fn(&S, usize) -> Element<S> + 'static,
        action: impl Fn(&mut S, usize, Pull) -> Landing + 'static,
    ) -> Self {
        self.on_pull = Some((Rc::new(look), Rc::new(action)));
        self
    }
}

impl<S: 'static> Widget<S> for ReorderRow<S> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: ReorderRow<S> = newer(newer_widget);
        self.gap = incoming.gap;
        self.frame = incoming.frame;
        self.least = incoming.least;
        self.selected = incoming.selected;
        self.on_select = incoming.on_select;
        self.on_middle_press = incoming.on_middle_press;
        self.on_move = incoming.on_move;
        self.on_pull = incoming.on_pull;
        let keys: Vec<(Key, ())> = incoming.tabs.iter().map(|(key, _)| (*key, ())).collect();
        if let Some(flight) = &mut self.flight {
            if !keys.iter().any(|(key, ())| *key == flight.key) {
                flight.vanish();
            }
        }
        self.tabs = incoming.tabs;
        match self.comings.turn_to(keys, |(), ()| {}) {
            true => Change::LAYOUT | Change::ANIMATE,
            // 换了先后、换了选着的：按新的一份重排。
            false => Change::LAYOUT,
        }
    }

    fn children(&mut self, app: &S) -> Children<S> {
        let mut tabs = std::mem::take(&mut self.tabs).into_iter().enumerate();
        // 前两个子控件是拖着时垫在底下的卡片、选着的那个底下的一块。
        let card = LiftCard {
            corner: Corner::Control,
        };
        let mut children = vec![Element::new(card), Element::new(BlockCard(Tone::High))];
        for seat in self.comings.seats() {
            let described = match seat.leaving {
                true => None,
                false => tabs.next(),
            };
            let mut tab = Element::new(match described {
                Some((index, (_, tab))) => Tab {
                    index,
                    frame: Some(tab.widget.frame()),
                    select: self.on_select.clone(),
                    content: Some(sliding(Axis::Horizontal, Shows::Head, Some(tab))),
                },
                None => Tab {
                    index: 0,
                    frame: None,
                    select: None,
                    content: Some(sliding(Axis::Horizontal, Shows::Head, None)),
                },
            });
            tab.key = Some(seat.key);
            children.push(tab);
        }
        children.extend(self.flown.and_then(|look| self.pulled_tab(app, look)));
        Children::New(children)
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let mut children = cx.children();
        if let Some(kept) = self.comings.drop_gone() {
            let tabs = kept.into_iter().map(|seat| children[seat + 2]);
            children = children[..2].iter().copied().chain(tabs).collect();
            let kept = children.iter().copied().chain(cx.float());
            cx.set_children(kept.map(Slot::Keep).collect());
        }
        self.land();
        let [card, block, tabs @ ..] = &children[..] else {
            unreachable!("卡片和垫着的那块一直在");
        };
        let (card, block) = (*card, *block);
        let room = constraints.inside(self.frame, cx.scale()).max;
        let gap = cx.px(self.gap);
        let sizes = self.measure(cx, tabs, room, gap);
        let height = sizes
            .iter()
            .fold(0.0_f32, |most, size| most.max(size.height));
        // 每个后面跟着一道间距，撑开了几成就占几成；最后那道不算。
        let mut start = 0.0;
        let mut starts = Vec::with_capacity(tabs.len());
        for (seat, size) in self.comings.seats().iter().zip(&sizes) {
            starts.push(start);
            start += size.width + gap * seat.open();
        }
        let content = (start - gap).max(0.0);
        let there: Vec<usize> = self.there().collect();
        let slots = there.iter().map(|seat| (starts[*seat], sizes[*seat].width));
        self.slide.arrange(slots.collect(), gap);
        let size = constraints.fit(self.frame, Extent::new(content, height), cx.scale());
        let scrolled = self.scroll_to_selected(cx, content, size.width);
        for (index, seat) in there.iter().enumerate() {
            starts[*seat] = self.slide.drawn(index);
        }
        let carried = self.slide.carried().map(|index| there[index]);
        // 卡片垫着谁谁就浮在上面，到卡片淡完：先放下的话卡片盖在它上面，指针也按到卡片上。
        for (seat, tab) in tabs.iter().enumerate() {
            let y = (height - sizes[seat].height) / 2.0;
            cx.place(*tab, starts[seat] - scrolled, y);
            cx.lift(*tab, carried == Some(seat));
            let stand = &self.comings.seats()[seat];
            let shown = match self
                .flight
                .as_mut()
                .filter(|flight| flight.key == stand.key)
            {
                Some(flight) => {
                    let size = sizes[seat];
                    let left = (starts[seat] - scrolled).round() as i32;
                    let (width, height) = (size.width.round() as i32, size.height.round() as i32);
                    flight.settle_at(Rect::new(left, y.round() as i32, width, height));
                    match stand.leaving {
                        true => 0.0,
                        false => flight.left_behind(),
                    }
                }
                None => 1.0,
            };
            cx.fade(*tab, shown);
        }
        let (left, right) = match self.selected {
            Some(index) => {
                let seat = there[index];
                let end = starts[seat] + sizes[seat].width;
                self.block.follow(tabs[seat], starts[seat], end)
            }
            None => {
                self.block.vanish();
                (0.0, 0.0)
            }
        };
        cx.measure(block, Constraints::tight(right - left, height));
        cx.place(block, left - scrolled, 0.0);
        if self.slide.is_moving() || !self.block.is_settled() {
            cx.animate();
        }
        match carried {
            Some(seat) => {
                let size = sizes[seat];
                cx.measure(card, Constraints::tight(size.width, size.height));
                let y = (height - size.height) / 2.0;
                cx.place(card, starts[seat] - scrolled, y);
            }
            None => {
                cx.measure(card, Constraints::tight(0.0, 0.0));
                cx.place(card, 0.0, 0.0);
            }
        }
        cx.lift(card, true);
        // 飞着时卡片跟着飞的那个走，原位上不留一张。
        let lift = self.slide.lift();
        cx.fade(card, if self.flight.is_some() { 0.0 } else { lift });
        let scale = cx.scale();
        self.flown = self.flight.as_ref().map(|flight| flight.look(lift, scale));
        // 已经飞着的只换地方：这一排可能正收起来、应用不再描述它，不能再问里面是什么。
        let flying = self.flown.and_then(|look| match cx.float() {
            Some(_) => {
                let content = None;
                Some(Element::new(PulledTab { content, look }))
            }
            None => self.pulled_tab(cx.app(), look),
        });
        cx.set_float(flying);
        size
    }

    /// 放得下时不裁：浮起来的那个的影子落在外面。
    fn overflow(&self) -> Overflow {
        match self.across.has_room(1.0) || self.across.has_room(-1.0) {
            true => Overflow::Clip,
            false => Overflow::Visible,
        }
    }

    fn reveal(&mut self, area: Rect, bounds: Rect) -> Change {
        let scale = f64::from(self.across.scale());
        let start = self.across.pixel_offset() as f64 - f64::from(bounds.x);
        self.across.reveal(
            (f64::from(area.x) + start) / scale,
            (f64::from(area.right()) + start) / scale,
        );
        Change::ANIMATE
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        let left = f64::from(cx.bounds().x) - self.across.pixel_offset() as f64;
        match *event {
            Event::Scroll {
                axis: Axis::Vertical,
                delta,
                ..
            } => self.turn(delta, cx),
            Event::Scroll { .. } => self.across.event(event, cx, WHEEL_STEP),
            Event::PointerPressed {
                x,
                button: PointerButton::Middle,
                ..
            } => {
                let (Some(index), Some(action)) = (
                    self.slide.index_at((x - left) as f32),
                    self.on_middle_press.clone(),
                ) else {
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
                let Some(index) = self.slide.index_at((x - left) as f32) else {
                    return Status::Ignored;
                };
                if let Some(action) = self.on_select.clone() {
                    cx.update(|app| action(app, index));
                }
                if self.on_move.is_some() {
                    self.slide.press(index, x);
                    cx.capture_pointer();
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                let Some(grabbed) = self.slide.grabbed() else {
                    return Status::Ignored;
                };
                // 拉在外面时它的位置回到原处，别的不让位。
                let moved = match self.pull(grabbed, (x, y), cx) {
                    true => self.slide.hold_back(),
                    false => self.slide.drag(x, cx.scale()),
                };
                cx.invalidate(moved.expect("刚看过按着"));
                Status::Handled
            }
            Event::PointerReleased { .. } => {
                if let Some(flight) = self.flight.as_mut().filter(|flight| flight.is_out()) {
                    flight.let_go();
                    let index = self.slide.grabbed().expect("拉在外面的还按着");
                    let (_, action) = self.on_pull.clone().expect("有动作才拉得出去");
                    cx.update(|app| action(app, index, Pull::Dropped));
                    cx.invalidate(Change::ANIMATE);
                }
                match self.slide.release() {
                    None => return Status::Ignored,
                    Some(Released::Pressed(_)) => return Status::Handled,
                    Some(Released::Returned) => {}
                    Some(Released::Moved { from, to }) => {
                        let action = self.on_move.clone().expect("按住时看过有");
                        cx.update(|app| action(app, from, to));
                    }
                }
                cx.invalidate(Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let (mut change, running) = self.slide.step(seconds);
        let across = self.across.animate(seconds);
        let came = self.comings.step(seconds);
        let flew = self
            .flight
            .as_mut()
            .is_some_and(|flight| flight.step(seconds));
        if self.block.step(seconds) || came || flew {
            change |= Change::LAYOUT;
        }
        let flying = self.flight.as_ref().is_some_and(Flight::is_moving);
        let settled = self.comings.is_settled() && self.block.is_settled() && !flying;
        Animation {
            change: change | across.change,
            running: running || across.running || !settled,
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic ReorderRow);

impl<S: 'static> ReorderRow<S> {
    /// 按着第 `index` 个的指针挪到了 `(x, y)`：出了这一排、在外面挪、回来了，告诉应用。返回是不是在外面。
    fn pull(&mut self, index: usize, (x, y): (f64, f64), cx: &mut EventCx<'_, S>) -> bool {
        let Some((_, action)) = self.on_pull.clone() else {
            return false;
        };
        let (bounds, scale) = (cx.bounds(), f64::from(cx.scale()));
        let reach = PULL_DISTANCE * scale;
        let outside = y < f64::from(bounds.y) - reach || y > f64::from(bounds.bottom()) + reach;
        let seat = self.there().nth(index).expect("按着的还在");
        let key = self.comings.seats()[seat].key;
        let pointer = (
            (x - f64::from(bounds.x)) as f32,
            (y - f64::from(bounds.y)) as f32,
        );
        // 上一个还在往回飞时又拉出另一个：跟着指针的是这一个。
        let flight = self.flight.take().filter(|flight| flight.key == key);
        if !outside {
            self.flight = flight.map(|mut flight| {
                flight.point_at(pointer);
                if flight.is_out() {
                    flight.go_home();
                    cx.update(|app| action(app, index, Pull::Back));
                }
                flight
            });
            return false;
        }
        let at = Pull::At((x / scale) as f32, (y / scale) as f32);
        let landing = cx.update(|app| action(app, index, at));
        let mut flight = flight.unwrap_or_else(|| {
            let left = self.slide.drawn(index) - self.across.pixel_offset() as f32;
            let width = self.slide.slot(index).1.round() as i32;
            let home = Rect::new(left.round() as i32, 0, width, bounds.height);
            Flight::new(key, home, pointer)
        });
        flight.point_at(pointer);
        flight.pull(landing);
        self.flight = Some(flight);
        true
    }

    /// 飞着的那个到了没有：到了就不再画它。被收走的等它在这一排里的位置也收拢了：早拿掉，正收着的那一格又露出来。
    fn land(&mut self) {
        let mut leaving = self.comings.seats().iter().filter(|seat| seat.leaving);
        self.flight = self
            .flight
            .take()
            .filter(|flight| !flight.is_over() || leaving.any(|seat| seat.key == flight.key));
    }

    /// 飞着的那个；这一排里已经没有它的，留着树上原来的样子。
    fn pulled_tab(&self, app: &S, look: FlightLook) -> Option<Element<S>> {
        let flight = self.flight.as_ref()?;
        let (tab, _) = self.on_pull.as_ref()?;
        let seats = self.comings.seats();
        let index = self.there().position(|seat| seats[seat].key == flight.key);
        Some(Element::new(PulledTab {
            content: index.map(|index| tab(app, index)),
            look,
        }))
    }

    /// 还要着的各个在这一串里排第几：序号按它们数，正收着的不算。
    fn there(&self) -> impl Iterator<Item = usize> + '_ {
        let seats = self.comings.seats().iter().enumerate();
        seats.filter(|(_, seat)| !seat.leaving).map(|(at, _)| at)
    }

    /// 各个（正收着的也算）排多大：占满的分剩下的，放不下的一起缩，都不窄过 `least`（本来就窄的按本来的）。撑开了几成的就按
    /// 几成分，旁边的一路让；里面照撑满了那么宽排。
    fn measure(
        &self,
        cx: &mut LayoutCx<'_, S>,
        tabs: &[NodeId],
        room: Extent,
        gap: f32,
    ) -> Vec<Extent> {
        let least = cx.px(self.least);
        let opens: Vec<f32> = self
            .comings
            .seats()
            .iter()
            .map(|seat| seat.open())
            .collect();
        let width = (room.width - gap * (opens.iter().sum::<f32>() - 1.0)).max(0.0);
        // 按内容的本来多宽；占满的没有。
        let natural: Vec<Option<f32>> = tabs
            .iter()
            .map(|tab| match cx.frame_of(*tab).width {
                Length::Fill(_) => None,
                _ => {
                    let loose = Constraints::new(f32::INFINITY, room.height);
                    Some(cx.measure(*tab, loose).width.ceil())
                }
            })
            .collect();
        let taken: f32 = natural
            .iter()
            .zip(&opens)
            .filter_map(|(natural, open)| natural.map(|natural| natural * open))
            .sum();
        let shares: f32 = natural
            .iter()
            .zip(&opens)
            .filter_map(|(natural, open)| natural.is_none().then_some(open))
            .sum();
        let share = ((width - taken) / shares).max(least);
        let wanted: Vec<f32> = natural
            .iter()
            .zip(&opens)
            .map(|(natural, open)| natural.unwrap_or(share) * open)
            .collect();
        let floors: Vec<f32> = wanted
            .iter()
            .zip(&opens)
            .map(|(width, open)| width.min(least * open))
            .collect();
        allocate(&wanted, &floors, width)
            .into_iter()
            .zip(tabs.iter().zip(opens))
            .map(|(shown, (tab, open))| {
                // 刚要撑开时一点没有，除不出来。
                let whole = match open > 0.0 {
                    true => (shown / open).round(),
                    false => 0.0,
                };
                let constraints = Constraints {
                    min: Extent::new(shown, 0.0),
                    max: Extent::new(whole, room.height),
                };
                cx.measure(*tab, constraints)
            })
            .collect()
    }

    /// 横着滚到哪（物理像素）：选着的那个换了、这一排变了，就滑到看得见它。第一次排版直接在那里。
    fn scroll_to_selected(&mut self, cx: &mut LayoutCx<'_, S>, content: f32, room: f32) -> f32 {
        let scale = cx.scale();
        let logical = |length: f32| f64::from(length / scale);
        self.across.arrange(logical(content), logical(room), scale);
        if let Some(index) = self.selected {
            let now = Some((index, self.slide.count(), room as i32));
            // 正撑开的，撑到哪跟到哪。
            if self.revealed != now || !self.comings.is_settled() {
                let (start, length) = self.slide.slot(index);
                let (left, right) = (logical(start), logical(start + length));
                match self.revealed {
                    Some(_) => {
                        self.across.reveal(left, right);
                        cx.animate();
                    }
                    None => self.across.show(left, right, logical(room)),
                }
                self.revealed = now;
            }
        }
        self.across.arrange(logical(content), logical(room), scale) as f32
    }

    /// 滚轮上下转：满一格换到前一个、后一个，到头为止。反方向从头攒。
    fn turn(&mut self, delta: ScrollDelta, cx: &mut EventCx<'_, S>) -> Status {
        let (Some(selected), Some(select)) = (self.selected, self.on_select.clone()) else {
            return Status::Ignored;
        };
        let turned = match delta {
            ScrollDelta::Steps(steps) => steps,
            ScrollDelta::Pixels(pixels) => pixels / f64::from(cx.scale()) / WHEEL_STEP,
            ScrollDelta::Released => {
                self.turned = 0.0;
                return Status::Handled;
            }
        };
        if turned * self.turned < 0.0 {
            self.turned = 0.0;
        }
        self.turned += turned;
        let whole = self.turned.trunc();
        self.turned -= whole;
        let last = self.slide.count() - 1;
        let wanted = (selected as f64 + whole).clamp(0.0, last as f64) as usize;
        if wanted != selected {
            cx.update(|app| select(app, wanted));
        }
        Status::Handled
    }
}

/// 一排里的一个：悬停时垫上窗口那一块悬停底，键盘焦点能停在上面、按空格回车选上它，读屏软件看到的是一个标签。
/// 按下、拖由外面那一排认。
struct Tab<S: 'static> {
    index: usize,
    /// 里面那个说的多宽；正收着的没有新描述，还照原来的。
    frame: Option<Frame>,
    select: Option<IndexAction<S>>,
    /// 交给树以后就空了。
    content: Option<Element<S>>,
}

impl<S: 'static> Widget<S> for Tab<S> {
    /// 只摆内容，悬停底由窗口那一块画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Tab<S> = newer(newer_widget);
        self.frame = incoming.frame.or(self.frame);
        self.index = incoming.index;
        self.select = incoming.select;
        self.content = incoming.content;
        Change::NONE
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        Children::New(self.content.take().into_iter().collect())
    }

    fn frame(&self) -> Frame {
        self.frame.expect("头一次描述时都还要着")
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let content = cx.children()[0];
        let size = cx.measure(content, constraints);
        cx.place(content, 0.0, 0.0);
        size
    }

    fn pointer_shape(&self) -> PointerShape {
        hand(self.select.is_some())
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
