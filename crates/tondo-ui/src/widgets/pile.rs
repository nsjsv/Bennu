//! 叠成一摞的几张（书架上的文件）：后来的压在前面的上面，往右错开一点，露出底下几张的边。新来的从上面落下来，拿走的在原地
//! 淡掉、右边的补过来。应用只说现在有哪几张，每张给一个 key。

use super::comings::Comings;
use super::sliding::{sliding, Shows};
use crate::element::{Element, Key};
use crate::units::{Axis, Constraints, Extent, Frame};
use crate::widget::{newer, Animation, Change, Children, LayoutCx, Slot, Widget};

/// 每张比底下那张往右错开多少（逻辑像素）。
const STEP: f32 = 4.0;
/// 新来的从多高落下来（逻辑像素）。
const DROP: f32 = 12.0;

pub struct Pile<S: 'static> {
    /// 从底下往上；交给树以后就空了。
    cards: Vec<(Key, Element<S>)>,
    comings: Comings<()>,
}

/// `cards` 从底下往上，一样大，各有一个 key。
pub fn pile<S: 'static>(cards: Vec<Element<S>>) -> Pile<S> {
    let keyed = |card: Element<S>| (card.key.expect("一摞里的每张都要认得出"), card);
    let cards: Vec<_> = cards.into_iter().map(keyed).collect();
    Pile {
        comings: Comings::here(cards.iter().map(|(key, _)| (*key, ()))),
        cards,
    }
}

impl<S: 'static> Widget<S> for Pile<S> {
    /// 只摆子控件，自己不画。
    fn paints(&self) -> bool {
        false
    }

    fn merge(&mut self, newer_widget: Box<dyn Widget<S>>) -> Change {
        let incoming: Pile<S> = newer(newer_widget);
        self.cards = incoming.cards;
        let now = self.cards.iter().map(|(key, _)| (*key, ())).collect();
        match self.comings.turn_to(now, |(), ()| {}) {
            true => Change::LAYOUT | Change::ANIMATE,
            false => Change::NONE,
        }
    }

    fn children(&mut self, _app: &S) -> Children<S> {
        let mut cards = std::mem::take(&mut self.cards).into_iter();
        // 走的留在原来的那一层，不翻到上面来。
        let seats = self.comings.seats().iter().map(|seat| {
            let card = match seat.leaving {
                true => None,
                false => cards.next().map(|(_, card)| card),
            };
            let mut slot = sliding(Axis::Horizontal, Shows::Head, card);
            slot.key = Some(seat.key);
            slot
        });
        Children::New(seats.collect())
    }

    fn frame(&self) -> Frame {
        Frame::default()
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, S>, constraints: Constraints) -> Extent {
        let mut cards = cx.children();
        if let Some(kept) = self.comings.drop_gone() {
            cards = kept.into_iter().map(|index| cards[index]).collect();
            cx.set_children(cards.iter().copied().map(Slot::Keep).collect());
        }
        let (step, drop) = (cx.px(STEP), cx.px(DROP));
        let mut left = 0.0_f32;
        let mut whole = Extent::ZERO;
        for (card, seat) in cards.into_iter().zip(self.comings.seats()) {
            let open = seat.open();
            let size = cx.measure(
                card,
                Constraints::new(f32::INFINITY, constraints.max.height),
            );
            let above = match seat.leaving {
                true => 0.0,
                false => ((1.0 - open) * drop).round(),
            };
            cx.place(card, left.round(), -above);
            cx.fade(card, (open * 255.0).round() / 255.0);
            whole.width = whole.width.max(left + size.width * open);
            whole.height = whole.height.max(size.height);
            left += step * open;
        }
        whole.width = whole.width.round();
        whole
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let moving = self.comings.step(seconds);
        Animation {
            change: if moving { Change::LAYOUT } else { Change::NONE },
            running: !self.comings.is_settled(),
            ..Animation::IDLE
        }
    }
}

crate::into_element!(generic Pile);
