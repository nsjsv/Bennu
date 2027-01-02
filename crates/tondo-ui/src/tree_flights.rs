//! 飞着的（[`crate::morph`]）：上一次画在哪、从哪来，画在哪一块的最上面，路上哪里看得见。

use std::collections::{HashMap, HashSet};

use tondo::{Image, Rect, Shift, SpringParams};

use super::{NodeId, Tree};
use crate::element::Key;
use crate::widget::{Departure, Morphing, Overflow, Sizing};

/// [`crate::morph`] 每次排版画在哪，按标签记：排版时问到的是上一次的，排完定范围时才换成这一次的。上一次没画的（滚出去了、
/// 早删了）新出现时就地淡入，不从很久以前的地方飞过来。
#[derive(Default)]
pub(super) struct Morphs {
    drawn: HashMap<Key, Drawn>,
    /// 有节点拿掉了、停住不飞了：它们的留到这次排完再扔，这次还要从那里飞过来。
    some_gone: bool,
    /// 这次排版里起飞了的。
    flown: HashSet<Key>,
    /// 这次排版里要从大的那份飞回来的（[`Tree::send_home`]），和不再飞、就地淡入的（[`Tree::pick_up`]）。
    recalled: Vec<(NodeId, Option<Departure>, SpringParams)>,
    /// 正在定范围的这一块是飞的舞台（[`Tree::is_stage`]）：是哪个节点、露出来的范围。
    pub(super) stage: Option<(NodeId, Rect)>,
    /// 飞着的。
    aloft: Vec<Aloft>,
    /// 上一次排版有飞着的：它们画过的地方还没盖掉。
    pub(super) was_aloft: bool,
    restyling: Restyling,
    passing: Option<Passing>,
}

/// 正在排的只是路上的一帧（[`crate::widget::LayoutCx::in_passing`]），来的地方画着的图是哪张。
pub(crate) struct Passing {
    pub(crate) picture: Option<Image>,
}

#[derive(Clone, Copy)]
struct Drawn {
    node: NodeId,
    /// 窗口里的物理像素。
    area: Rect,
}

struct Aloft {
    id: NodeId,
    stage: NodeId,
    sizing: Sizing,
    /// 飞回自己地方的（[`Morphing::homeward`]）还差多远。
    homeward: Option<i32>,
}

/// 正在排的子控件换了样子没有：只有换了的时候排的才飞。
#[derive(Clone, Default)]
pub(crate) enum Restyling {
    #[default]
    No,
    /// 换了：各从上次画的地方飞来（[`crate::widget::LayoutCx::restyling`]）。
    Yes,
    /// 换来的是一整份新的，接着换走的那一份（[`crate::widget::LayoutCx::taking_over`]）。
    After(Takeover),
}

/// 换来的大图从哪里长大，算它来了多久（秒，[`Morphing::age`]），这一趟飞多快。
#[derive(Clone)]
pub(crate) struct Takeover {
    pub(crate) from: Departure,
    pub(crate) age: f64,
    pub(crate) pace: SpringParams,
}

impl Morphs {
    /// 又要排一次版。
    pub(super) fn lay_out(&mut self) {
        self.flown.clear();
    }

    /// 要重新定范围：谁飞着到时再说。
    pub(super) fn land(&mut self) {
        self.was_aloft = !self.aloft.is_empty();
        self.aloft.clear();
    }

    pub(super) fn take_off(&mut self, id: NodeId, stage: NodeId, morph: Morphing) {
        let (dx, dy) = morph.shift.unwrap_or_default();
        let homeward = morph.homeward.then(|| dx.abs().max(dy.abs()));
        // 换走的从底下走，不挡着换来的；连着换走好几张时，刚走的又远又大，在最底下，不挡着快到的。
        let at = match homeward {
            Some(_) => (self.aloft).partition_point(|other| other.homeward > homeward),
            None => self.aloft.len(),
        };
        let sizing = morph.sizing;
        let flight = Aloft {
            id,
            stage,
            sizing,
            homeward,
        };
        self.aloft.insert(at, flight);
    }

    pub(super) fn lose_some(&mut self) {
        self.some_gone = true;
    }

    #[cfg(test)]
    pub(super) fn drawn_areas(&self) -> HashMap<Key, Rect> {
        let drawn = self.drawn.iter();
        drawn.map(|(tag, drawn)| (*tag, drawn.area)).collect()
    }

    /// 从头记一遍：返回刚才有没有飞着的，和记着的都在哪（有拿掉了还没扔的时对不上，不给）。
    #[cfg(test)]
    pub(super) fn forget_for_check(&mut self) -> (bool, Option<HashMap<Key, Rect>>) {
        let drawn = (!self.some_gone).then(|| self.drawn_areas());
        if drawn.is_some() {
            self.drawn.clear();
        }
        (self.was_aloft, drawn)
    }
}

impl<S: 'static> Tree<S> {
    /// 节点现在摆的地方离它最后的地方差 `detour`（物理像素）：它自己正在路上（列表里换位置的那一格）。里面飞着的（[`crate::morph`]）
    /// 往最后的地方飞，不追着它：追的话那边也在动，一路落在后面。
    pub(crate) fn detour(&mut self, id: NodeId, detour: (i32, i32)) {
        if self.node(id).detour != detour {
            self.node_mut(id).detour = detour;
            self.unsettle(id);
        }
    }

    /// 这一次排完了：拿掉的、停住的画在哪不用再记。
    pub(super) fn forget_gone_morphs(&mut self) {
        if std::mem::take(&mut self.morphs.some_gone) {
            let mut drawn = std::mem::take(&mut self.morphs.drawn);
            drawn.retain(|_, drawn| self.contains(drawn.node) && !self.node(drawn.node).frozen);
            self.morphs.drawn = drawn;
        }
    }

    /// `id` 里面的画在哪，按标签 `tag` 记下；换了标签、不飞了的，原来那一份拿掉。
    pub(super) fn record_morph(&mut self, id: NodeId, tag: Option<Key>) {
        let node = self.node_mut(id);
        let before = std::mem::replace(&mut node.drawn_as, tag);
        if let Some(stale) = before.filter(|before| Some(*before) != tag) {
            if self
                .morphs
                .drawn
                .get(&stale)
                .is_some_and(|drawn| drawn.node == id)
            {
                self.morphs.drawn.remove(&stale);
            }
        }
        if let Some(tag) = tag {
            let area = self.bounds(self.node(id).children[0]);
            self.morphs.drawn.insert(tag, Drawn { node: id, area });
        }
    }

    /// `id` 整块挪了 `shift`：记着的跟着挪。
    pub(super) fn carry_morph(&mut self, id: NodeId, shift: Shift) {
        let Some(tag) = self.node(id).drawn_as else {
            return;
        };
        let drawn = self.morphs.drawn.get_mut(&tag);
        if let Some(drawn) = drawn.filter(|drawn| drawn.node == id) {
            drawn.area = drawn.area.shifted(shift);
        }
    }

    /// 里面飞着的画在 `id` 这一块的最上面：换来的内容盖在换走的上面（[`Tree::lay_over`]），或者它自己说是
    /// （[`crate::widget::Widget::is_stage`]）。
    pub(super) fn is_stage(&self, id: NodeId) -> bool {
        self.node(id).laid_over || self.widget(id).is_stage()
    }

    /// `id` 这个舞台上有飞着的，或者刚才还有：里面的滚动区不能只画自己、不能整块挪像素，飞着的画在它上面。
    pub(super) fn is_flown_over(&self, id: NodeId) -> bool {
        self.widget(id).is_stage() && (self.morphs.was_aloft || !self.morphs.aloft.is_empty())
    }

    /// 飞着的 `id` 在 `stage` 上（露出来的是 `area`）哪里看得见：它要落进的滚动区只在滚的方向上裁它（列头的边），横过来
    /// 不裁，从隔壁一栏、从上面的大图飞过来一路都在；不在滚动区里的到处都看得见。`lane` 是落下以后露得出来的那块。
    pub(super) fn flight_area(&self, id: NodeId, stage: NodeId, area: Rect, lane: Rect) -> Rect {
        std::iter::successors(self.parent(id), |node| self.parent(*node))
            .take_while(|node| Some(*node) != self.parent(stage))
            .map(|node| self.widget(node))
            .find(|around| around.overflow() == Overflow::Scroll)
            .map_or(area, |scroll| scroll.flight_area(lane, area))
    }

    /// `stage` 这一块上飞着的，按画的顺序：各走各的会叠在一起，字画在图标上面，不被别的图标遮住。
    pub(super) fn aloft_on(&self, stage: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        [Sizing::Grows, Sizing::Kept]
            .into_iter()
            .flat_map(move |sizing| {
                let aloft = self.morphs.aloft.iter();
                aloft.filter(move |flight| (flight.stage, flight.sizing) == (stage, sizing))
            })
            .map(|flight| flight.id)
    }

    /// 大的要从标签是 `home` 的小的那份长大：小的上一次排版画在哪、画的哪张图。它还在飞回去的路上（翻过去又翻回来）的话不飞了，在自己的
    /// 地方淡入：同一个东西只飞一份。
    pub(crate) fn pick_up(&mut self, home: Key, pace: SpringParams) -> Option<Departure> {
        let &Drawn { node, area } = self.morphs.drawn.get(&home)?;
        let small = self.contains(node).then_some(node);
        let homeward = |node: &NodeId| {
            let small = self.widget(*node).morph(area);
            small.is_some_and(|small| small.homeward)
        };
        if let Some(node) = small.filter(homeward) {
            self.morphs.recalled.push((node, None, pace));
        }
        let picture = small.and_then(|node| self.picture_drawn(node));
        Some(Departure { area, picture })
    }

    /// 标签是 `tag` 的上一次排版画在哪：它从那里飞过来。
    pub(crate) fn morphed_from(&mut self, tag: Key) -> Option<Departure> {
        let &Drawn { node, area } = self.morphs.drawn.get(&tag)?;
        self.morphs.flown.insert(tag);
        let still_there = self.contains(node).then_some(node);
        Some(Departure {
            area,
            picture: still_there.and_then(|node| self.picture_drawn(node)),
        })
    }

    /// 标了 [`crate::morph`] 的 `id` 画着的那张图。从它里面那一块找起：放大缩小时它从自己原来的样子变过来，问的时候它自己正取出来排着。
    fn picture_drawn(&self, id: NodeId) -> Option<Image> {
        self.picture_inside(self.node(id).children[0])
    }

    /// `id` 里画着的那张图。
    pub(crate) fn picture_inside(&self, id: NodeId) -> Option<Image> {
        let mut children = self.node(id).children.iter();
        let own = self.widget(id).picture();
        own.or_else(|| children.find_map(|child| self.picture_inside(*child)))
    }

    /// 大的那份在换走的 `leaving` 里：标签是 `home` 的小的那份从大的那里飞回自己的地方，大的不再画。小的上一次没画着（滚出去
    /// 了）的不飞。
    pub(crate) fn send_home(&mut self, home: Key, leaving: NodeId, pace: SpringParams) {
        let Some(&Drawn { node, area }) = self.morphs.drawn.get(&home) else {
            return;
        };
        let Some((Morphing { tag, .. }, area_of_large)) = self.morph_inside(leaving) else {
            return;
        };
        if !self.contains(node) {
            return;
        }
        let small = self.widget(node).morph(area);
        if small.and_then(|small| small.origin) == Some(tag) {
            self.morphs.flown.insert(tag);
            let from = Departure {
                area: area_of_large,
                picture: self.picture_inside(leaving),
            };
            self.morphs.recalled.push((node, Some(from), pace));
        }
    }

    /// 要飞回来的都起飞、不飞的停下，排完一遍才做：小的那份可能排在大的前面。有起飞的要再排一遍。
    pub(super) fn recall_morphs(&mut self) -> bool {
        let recalled = std::mem::take(&mut self.morphs.recalled);
        let mut any = false;
        for (id, from, pace) in recalled {
            // 起飞的那次排版里，小的那份可能刚好滚出去、拿掉了。
            if self.contains(id) {
                let mut widget = self.take_widget(id);
                let change = widget.recall(from, pace);
                self.put_widget(id, widget);
                self.apply(id, change);
                any = true;
            }
        }
        any
    }

    pub(crate) fn restyling(&self) -> &Restyling {
        &self.morphs.restyling
    }

    pub(crate) fn set_restyling(&mut self, restyling: Restyling) -> Restyling {
        std::mem::replace(&mut self.morphs.restyling, restyling)
    }

    pub(crate) fn passing(&self) -> Option<&Passing> {
        self.morphs.passing.as_ref()
    }

    pub(crate) fn set_passing(&mut self, passing: Option<Passing>) -> Option<Passing> {
        std::mem::replace(&mut self.morphs.passing, passing)
    }

    /// 换走的内容（[`Self::freeze`]）里，这次排版飞到新内容里去了的不再画：同一个东西只有一份。
    pub(crate) fn hide_flown(&mut self, id: NodeId) {
        let mut pending = vec![id];
        while let Some(next) = pending.pop() {
            let morph = self.widget(next).morph(self.bounds(next));
            let children = &self.node(next).children;
            match morph.is_some_and(|morph| self.morphs.flown.contains(&morph.tag)) {
                // 只藏里面的：它自己多浓归装着它的管。
                true => self.fade(children[0], 0.0),
                false => pending.extend_from_slice(children),
            }
        }
    }

    /// `id` 里标了 [`crate::morph`] 的那一块，现在画在哪。里面正换着内容时是换来的那一份（排在前面）。
    pub(crate) fn morph_inside(&self, id: NodeId) -> Option<(Morphing, Rect)> {
        let node = self.node(id);
        match self.widget(id).morph(node.bounds) {
            Some(morph) => Some((morph, self.bounds(node.children[0]))),
            None => {
                let mut children = node.children.iter();
                children.find_map(|child| self.morph_inside(*child))
            }
        }
    }
}
