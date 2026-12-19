//! 按住拖着要放到别处的东西（[`crate::EventCx::carry`]）：指针归按住的那个，框架另外沿指针下面那一串往上问谁接
//! （[`Event::CarryOver`]），换了接的，原来那个收到离开。

use std::time::Instant;

use super::{Common, Pane};
use crate::tree::{NodeId, Tree};
use crate::widget::{Event, Status};
use crate::App;

#[derive(Clone, Copy, Default)]
pub(super) struct Carry {
    taker: Option<NodeId>,
}

impl Carry {
    pub(super) fn forget_removed<S>(self, tree: &Tree<S>) -> Self {
        Self {
            taker: self.taker.filter(|id| tree.contains(*id)),
        }
    }
}

impl<A: App> Pane<A> {
    pub(super) fn carry_over(
        &mut self,
        common: &mut Common<A>,
        carry: Carry,
        (x, y): (f64, f64),
        now: Instant,
    ) {
        let path = self.hit(x, y);
        let event = Event::CarryOver { x, y };
        let taker = path
            .iter()
            .rev()
            .copied()
            .find(|id| self.send(common, *id, &event, now) == Status::Handled);
        if let Some(previous) = carry.taker.filter(|previous| Some(*previous) != taker) {
            self.send(common, previous, &Event::CarryLeft, now);
        }
        self.carry = Some(Carry { taker });
    }

    pub(super) fn end_carry(&mut self, common: &mut Common<A>, carry: Carry, now: Instant) {
        if let Some(taker) = carry.taker.filter(|id| self.tree.contains(*id)) {
            self.send(common, taker, &Event::CarryLeft, now);
        }
    }
}
