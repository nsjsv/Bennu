//! 同一个地方换成另一样东西（地址栏的输入框换回一段段的路径，文件区从列表换成分栏，预览换了一个文件）：旧的盖在上面淡掉，
//! 新的怎么来见 [`Arrival`]，分得出先后的（走进文件夹、换到右边的标签）还从那一边挪过来一点，见 [`Whereabouts`]。换没换
//! 按内容的 key 认。新的还没读好时先交一个 [`awaiting`]：旧的留着，不空一下。
//!
//! 旧的应用已经不再描述，这里留着原来那棵子树，停在换走时的样子（[`LayoutCx::freeze`]），淡完从树里拿掉。

use std::hash::Hash;
use std::time::Duration;

use tondo::{Spring, SpringParams};

use super::appear::{Appear, Appearance};
use super::delayed::delayed;
use super::layout::space;
use super::morph::{flight, pace_after};
use crate::element::{hash_key, Element, Key};
use crate::tree::{NodeId, Takeover};
use crate::units::{Constraints, Extent, Frame};
use crate::widget::{
    newer, Animation, Change, Children, Departure, Event, EventCx, LayoutCx, Overflow,
    PointerReach, Slot, Status, Widget,
};

/// 新的从旁边多远挪过来（逻辑像素）。伸到外面的那一截落在两边的留白里，不裁。
const DRIFT: f32 = 16.0;

/// 内容在哪，和换走的那一样比出新的从哪边来。
#[derive(Default)]
struct Whereabouts {
    /// 一层层套着的（文件夹）：外面各层的 key。
    outer: Vec<Key>,
    /// 一排里的（标签）：第几个。
    index: usize,
}

/// 新的怎么来。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrival {
    /// 马上就在底下，旧的从上面淡掉。
    AtOnce,
    /// 两边画的是同一批东西（[`Swap::flying`]）。
    Flying,
    /// 跟着旧的淡掉淡入（[`Swap::fading_in`]、[`Swap::crossfading`]）。
    FadingIn,
}

pub struct Swap<S: 'static> {
    /// 新描述带来的内容：没换就照常更新，换了留到排版时，那时才能留着旧的、另建新的。
    incoming: Option<Element<S>>,
    frame: Frame,
    key: Option<Key>,
    /// 上一样读好了的内容和它在哪：从哪边来和它比，中间等的那一会儿不算。
    came_from: Option<Key>,
    whereabouts: Whereabouts,
    arrival: Arrival,
    /// 交来的是「还没读好」（[`awaiting`]）：旧的再留这么久。
    patience: Option<Duration>,
    /// 现在这一样小的那一份的标签（[`Swap::homing`]），新描述里的是哪个。
    home: Option<Key>,
    incoming_home: Option<Key>,
    /// 正在淡掉的那一个，和它小的那一份。
    leaving: Option<NodeId>,
    leaving_home: Option<Key>,
    /// 新的还没读好，旧的先不淡。
    held: bool,
    /// 等够了，旧的下次排版时走。
    released: bool,
    /// 现在这一个来了几成，旧的还剩几成。
    arriving: Appear,
    fading: Appear,
    /// 新的从哪边挪过来（1 是右边，-1 是左边），挪了几成。
    side: f32,
    drift: Appear,
    painted: (Appearance, Appearance, Appearance),
    /// 飞着的走了几成，和它们同时到（[`flight`]）：到了以前新的都盖在上面，飞的不被自己那一栏裁掉。
    flight: Spring,
    /// 要框架过多久叫醒。
    wake: Option<Duration>,
}

/// `content` 换了 key 时，原来的留在原处淡掉。
pub fn swap<S: 'static>(content: Element<S>) -> Swap<S> {
    Swap {
        frame: content.widget.frame(),
        key: content.key,
        came_from: content.key,
        whereabouts: Whereabouts::default(),
        arrival: Arrival::AtOnce,
        patience: None,
        incoming: Some(content),
        home: None,
        incoming_home: None,
        leaving: None,
        leaving_home: None,
        held: false,
        released: false,
        arriving: Appear::shown(),
        fading: Appear::hidden(),
        side: 0.0,
        drift: Appear::shown(),
        painted: (
            Appear::shown().look(),
            Appearance::HIDDEN,
            Appear::shown().look(),
        ),
        flight: Spring::new(1.0, SpringParams::REARRANGE),
        wake: None,
    }
}

/// 有时有、有时没有的一块（浮在上面的按钮、搜索条、压暗的那层）：来了淡入，没了照原样淡掉。
pub fn come_and_go<S: 'static>(content: Option<Element<S>>) -> Swap<S> {
    let there = content.is_some();
    let content = content.unwrap_or_else(|| space(0, 0).into());
    swap(content.key(there)).fading_in()
}

const HINT: &str = "还没读好的提示";

/// 要换成的内容还没读好：原来的再留 `patience` 这么久（点不到，点到的是底下还看不见的 `hint`），还没好才淡成 `hint`。读得快的
/// 从旧的直接淡成新的，中间不空、不闪一下「加载中」；提示露面以后才来的淡入。一直在等的不重新计时。
pub fn awaiting<S: 'static>(hint: impl Into<Element<S>>, patience: Duration) -> Swap<S> {
    swap(Element::from(delayed(hint, patience)).key(HINT)).holding(patience)
}

impl<S: 'static> Swap<S> {
    /// 两边画的是同一批东西，只是样子不同：都有的从旧的那里飞到新的那里，只有新样子才有的等飞过一半再淡入。没说时新的
    /// 马上就在。
    pub fn flying(mut self) -> Self {
        self.arrival = Arrival::Flying;
        self
    }

    /// 两边是不相干的东西（两份文件）：旧的淡掉，新的淡入。头一个也从空处淡入。
    pub fn fading_in(mut self) -> Self {
        self.arrival = Arrival::FadingIn;
        self.arriving = Self::arrival_of(self.arrival);
        self.painted.0 = self.arriving.look();
        self
    }

    /// 两边是同一样东西的两种画法（类型图标换成缩略图）：旧的淡掉，新的淡入。头一个直接在，滚进来的不从空处冒出来。
    pub fn crossfading(mut self) -> Self {
        self.arrival = Arrival::FadingIn;
        self
    }

    /// 这一样是真的读好以前垫着的（图还没解出来时的类型图标）：原来的再留 `patience` 这么久，还没好才换成它，中间不闪一下。
    /// 前面什么都没有时它马上就在。
    pub fn holding(mut self, patience: Duration) -> Self {
        self.patience = Some(patience);
        self
    }

    /// 这一样在别处还画着一份小的，是标签为 `home` 的 [`crate::morph`]，[`crate::Morph::grown_from`] 指着这里的大图：换来时
    /// 从小的那里长大，换走时小的从这里飞回自己的地方。换得多快都飞，换得越快飞得越快。
    /// 淡入的（[`Swap::crossfading`]）只在换走时飞。
    pub fn homing(mut self, home: impl Hash) -> Self {
        self.home = Some(hash_key(&home));
        self.incoming_home = self.home;
        self
    }

    /// 内容是一层层套着的，`outer` 是它外面各层的 key：走进去的从右边挪过来，走出来的从左边，不套着的原地换。
    pub fn nested(mut self, outer: impl Iterator<Item: Hash>) -> Self {
        self.whereabouts.outer = outer.map(|key| hash_key(&key)).collect();
        self
    }

    /// 内容是横着一排里的第 `index` 个：换到后面的从右边挪过来，换到前面的从左边。
    pub fn in_row(mut self, index: usize) -> Self {
        self.whereabouts.index = index;
        self
    }

    /// 换到 `key`（在 `to`）时新的从哪边来：1 是右边，-1 是左边，0 是原地换。
    fn side_of(&self, key: Option<Key>, to: &Whereabouts) -> f32 {
        let from = &self.whereabouts;
        let inside = |outer: &[Key], key: Option<Key>| key.is_some_and(|key| outer.contains(&key));
        if inside(&to.outer, self.came_from) || to.index > from.index {
            1.0
        } else if inside(&from.outer, key) || to.index < from.index {
            -1.0
        } else {
            0.0
        }
    }

    fn arrival_of(arrival: Arrival) -> Appear {
        match arrival {
            Arrival::AtOnce | Arrival::Flying => Appear::shown(),
            Arrival::FadingIn => {
                let mut arriving = Appear::hidden();
                arriving.come();
                arriving
            }
        }
    }

    fn look(&self) -> (Appearance, Appearance, Appearance) {
        (self.arriving.look(), self.fading.look(), self.drift.look())
    }

    /// 新描述还是现在这一样、也没有正在淡掉的：照常就地更新就行。
    fn in_place(&self, incoming: Option<Key>) -> bool {
        self.leaving.is_none() && incoming == self.key
    }

    /// 换成 `content`：现在这一个留下来淡掉；还在等的（提示还没露面）直接拿掉，淡掉的还是等之前的那一个。
    fn exchange(&mut self, cx: &mut LayoutCx<'_, S>, content: Element<S>) {
        // 提示已经露面了：它底下是空的，新的一下子就在会蹦出来。
        let after_hint = !self.held && self.key == Some(hash_key(&HINT));
        self.key = content.key;
        let home = std::mem::replace(&mut self.home, self.incoming_home);
        if self.held {
            let leaving = self.leaving.expect("留着旧的才叫等");
            cx.set_children(vec![Slot::New(content), Slot::Keep(leaving)]);
        } else {
            // 上一个还没淡完又换了：它直接拿掉，只留刚换走的这一个，从现在画着的浓淡接着走。
            let current = cx.children()[0];
            cx.set_children(vec![Slot::New(content), Slot::Keep(current)]);
            cx.freeze(current);
            cx.lay_over(current, false);
            self.leaving = Some(current);
            self.leaving_home = home;
            self.fading = std::mem::replace(&mut self.arriving, Appear::shown());
        }
        self.wake = self.patience;
        self.held = self.patience.is_some();
        self.arriving = match self.held {
            true => Appear::hidden(),
            false if after_hint => Self::arrival_of(Arrival::FadingIn),
            false => Self::arrival_of(self.arrival),
        };
        if self.side != 0.0 {
            self.drift = Appear::hidden();
            self.drift.come();
        }
        if self.arrival == Arrival::Flying {
            self.flight = flight(SpringParams::REARRANGE);
        }
        if !self.held {
            self.fading.leave();
        }
        self.painted = self.look();
        cx.animate();
    }

    /// 旧的走了：它小的那一份从大图那里飞回去。返回新的从哪里长大。
    fn send_home(&self, cx: &mut LayoutCx<'_, S>) -> Option<Takeover> {
        let leaving = self.leaving?;
        let grows = self.home.filter(|_| self.arrival == Arrival::AtOnce);
        let large = self
            .leaving_home
            .and_then(|home| Some((home, cx.morph_inside(leaving)?)));
        let pace = match large {
            // 垫着的换成真的，还是这一张：接着从它那么大长开。
            Some((leaving_home, (large, area))) if self.home == Some(leaving_home) => {
                let picture = cx.picture_inside(leaving);
                return grows.and(Some(Takeover {
                    from: Departure { area, picture },
                    age: large.age,
                    pace: large.pace,
                }));
            }
            Some((leaving_home, (large, _))) => {
                let pace = pace_after(large.age);
                cx.send_home(leaving_home, leaving, pace);
                pace
            }
            None => SpringParams::REARRANGE,
        };
        Some(Takeover {
            from: cx.pick_up(grows?, pace)?,
            age: 0.0,
            pace,
        })
    }
}

impl<S: 'static> Widget<S> for Swap<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn pointer_reach(&self) -> PointerReach {
        PointerReach::Content
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Swap<S> = newer(newer_widget);
        let change = Change::layout_if(&self.frame, &incoming.frame);
        self.frame = incoming.frame;
        self.arrival = incoming.arrival;
        if incoming.patience.is_some() {
            self.side = 0.0;
        } else {
            if incoming.key != self.came_from {
                self.side = self.side_of(incoming.key, &incoming.whereabouts);
            }
            self.came_from = incoming.key;
            self.whereabouts = incoming.whereabouts;
        }
        self.patience = incoming.patience;
        self.incoming = incoming.incoming;
        self.incoming_home = incoming.home;
        match self.in_place(incoming.key) {
            true => {
                self.home = incoming.home;
                change
            }
            false => change | Change::LAYOUT,
        }
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let key = self.incoming.as_ref().and_then(|content| content.key);
        match self.in_place(key) {
            true => Children::New(self.incoming.take().into_iter().collect()),
            false => Children::Keep,
        }
    }

    fn frame(&self) -> Frame {
        self.frame
    }

    /// 旧的还是换走时那么大，这里让出一条以后它会伸到外面，压着下面的东西。
    fn overflow(&self) -> Overflow {
        let waited = self.patience.is_some() || self.arrival == Arrival::FadingIn;
        match self.leaving.is_some() && waited {
            true => Overflow::Clip,
            false => Overflow::Visible,
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let mut swapped = false;
        if let Some(content) = self.incoming.take() {
            if content.key == self.key {
                self.home = self.incoming_home;
                cx.update_child(cx.children()[0], content);
            } else {
                self.exchange(cx, content);
                swapped = true;
            }
        }
        if self.leaving.is_some() && !self.held && self.fading.is_settled() {
            let current = cx.children()[0];
            cx.set_children(vec![Slot::Keep(current)]);
            self.leaving = None;
        }
        let current = cx.children()[0];
        let parted = std::mem::take(&mut self.released) || swapped && !self.held;
        let before = parted.then(|| self.send_home(cx)).flatten();
        let flies = swapped && self.arrival == Arrival::Flying;
        let size = match before {
            Some(before) => cx.taking_over(before, |cx| cx.measure(current, constraints)),
            None => cx.restyling(flies, |cx| cx.measure(current, constraints)),
        };
        let (arriving, fading, drift) = self.painted;
        let from = self.side * DRIFT * cx.scale();
        cx.place(current, drift.offset(from) as f32, 0.0);
        cx.fade(current, arriving.opacity());
        if let Some(leaving) = self.leaving {
            if parted {
                cx.hide_flown(leaving);
            }
            cx.fade(leaving, fading.opacity());
            match self.held {
                // 还当它是这里的内容：上面多出一条时跟着往下让，不盖住人家。
                true => cx.place(leaving, 0.0, 0.0),
                false => cx.leave_in_place(leaving),
            }
        }
        let flying = self.leaving.is_some() || !self.flight.is_settled();
        match self.home {
            // 换来的在上面：翻过去马上看得见，不等旧的淡完。
            Some(_) => cx.lift(current, self.leaving.is_some()),
            None => cx.lay_over(current, self.arrival == Arrival::Flying && flying),
        }
        size
    }

    /// 等够了：旧的淡掉，垫着的出来。
    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, S>) -> Status {
        match event {
            Event::Wake if self.held => {
                self.held = false;
                self.released = true;
                self.arriving = Self::arrival_of(self.arrival);
                self.fading.leave();
                cx.invalidate(Change::ANIMATE | Change::LAYOUT);
                Status::Handled
            }
            _ => Status::Ignored,
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let was_running = !self.fading.is_settled();
        let was_flying = !self.flight.is_settled();
        self.arriving.step(seconds);
        self.fading.step(seconds);
        self.drift.step(seconds);
        self.flight.step(seconds);
        let flying = !self.flight.is_settled();
        let fading = !self.fading.is_settled();
        let look = self.look();
        // 停下的那一帧一定重排一次：淡完的旧的拿掉，飞到了的新的回到自己垫底。
        let change = match (was_running && !fading) || (was_flying && !flying) {
            true => Change::LAYOUT,
            false => Change::layout_if(&self.painted, &look),
        };
        self.painted = look;
        Animation {
            change,
            running: fading || flying || !self.arriving.is_settled() || !self.drift.is_settled(),
            wake: self.wake.take(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Swap);
