//! 一串认 key 的东西来来去去（一排标签、停靠栏的各格）：来了的从零撑开，没了的留在原来的位置收到零，再从这一串里拿掉。
//! 应用只说现在有哪些。

use tondo::{Spring, SpringParams};

use crate::element::Key;

/// 一个位子；`what` 是控件跟着它记的东西。
pub(super) struct Seat<W> {
    pub(super) key: Key,
    pub(super) what: W,
    /// 应用不要它了，正收着。
    pub(super) leaving: bool,
    open: Spring,
}

impl<W> Seat<W> {
    /// 撑开了几成（0–1）。
    pub(super) fn open(&self) -> f32 {
        self.open.value().clamp(0.0, 1.0) as f32
    }

    fn is_gone(&self) -> bool {
        self.leaving && self.open.is_settled()
    }
}

pub(super) struct Comings<W> {
    seats: Vec<Seat<W>>,
}

impl<W> Comings<W> {
    /// 头一次描述时就在的，不从零长出来。
    pub(super) fn here(now: impl IntoIterator<Item = (Key, W)>) -> Self {
        let seat = |(key, what)| Seat {
            key,
            what,
            leaving: false,
            open: Spring::new(1.0, SpringParams::REARRANGE),
        };
        Self {
            seats: now.into_iter().map(seat).collect(),
        }
    }

    /// 现在有的是 `now`，按这个先后；原来就在的用 `renew` 换上新的。没了的留在它前面那一个后面。返回有没有要动的。
    pub(super) fn turn_to(&mut self, now: Vec<(Key, W)>, renew: impl Fn(&mut W, W)) -> bool {
        // 大多数时候还是那几个：不用一个个对。
        let there = self.seats.iter().map(|seat| (seat.key, seat.leaving));
        if there.eq(now.iter().map(|(key, _)| (*key, false))) {
            for (seat, (_, what)) in self.seats.iter_mut().zip(now) {
                renew(&mut seat.what, what);
            }
            return !self.is_settled();
        }
        let before = std::mem::take(&mut self.seats);
        let mut previous = None;
        let mut leaving = Vec::new();
        let mut there = Vec::new();
        for seat in before {
            let key = seat.key;
            match now.iter().any(|(now, _)| *now == key) {
                true => there.push(seat),
                false => leaving.push((previous, seat)),
            }
            previous = Some(key);
        }
        for (key, what) in now {
            let mut seat = match there.iter().position(|seat| seat.key == key) {
                Some(index) => {
                    let mut seat = there.swap_remove(index);
                    renew(&mut seat.what, what);
                    seat
                }
                None => Seat {
                    key,
                    what,
                    leaving: false,
                    open: Spring::new(0.0, SpringParams::REARRANGE),
                },
            };
            seat.leaving = false;
            seat.open.set_target(1.0);
            self.seats.push(seat);
        }
        for (previous, mut seat) in leaving {
            seat.leaving = true;
            seat.open.set_target(0.0);
            let after = |previous| self.seats.iter().position(|seat| seat.key == previous);
            let at = previous.and_then(after).map_or(0, |index| index + 1);
            self.seats.insert(at, seat);
        }
        !self.is_settled()
    }

    pub(super) fn seats(&self) -> &[Seat<W>] {
        &self.seats
    }

    pub(super) fn seats_mut(&mut self) -> &mut [Seat<W>] {
        &mut self.seats
    }

    /// 收到零了的拿掉。返回原来排第几的留下了；一个都没拿掉时是 `None`。
    pub(super) fn drop_gone(&mut self) -> Option<Vec<usize>> {
        if !self.seats.iter().any(Seat::is_gone) {
            return None;
        }
        let kept = |(index, seat): (usize, &Seat<W>)| (!seat.is_gone()).then_some(index);
        let kept = self.seats.iter().enumerate().filter_map(kept).collect();
        self.seats.retain(|seat| !seat.is_gone());
        Some(kept)
    }

    pub(super) fn is_settled(&self) -> bool {
        self.seats.iter().all(|seat| seat.open.is_settled())
    }

    /// 推一帧。返回这之前在不在动：停下的那一帧也要排一遍，收到零的在那时拿掉。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        let moving = !self.is_settled();
        for seat in &mut self.seats {
            seat.open.step(seconds);
        }
        moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::hash_key;

    fn order(comings: &Comings<()>) -> Vec<(Key, bool)> {
        let seats = comings.seats().iter();
        seats.map(|seat| (seat.key, seat.leaving)).collect()
    }

    /// 没了的留在原来的地方收，几个挨着的先后不变；收完才拿掉。
    #[test]
    fn what_is_gone_shrinks_where_it_was() {
        let [a, b, c, d, e] = [1, 2, 3, 4, 5].map(|each| hash_key(&each));
        let mut comings = Comings::here([a, b, c, d].map(|key| (key, ())));
        assert!(comings.turn_to(vec![(d, ()), (e, ())], |(), ()| {}));
        assert_eq!(
            order(&comings),
            [(a, true), (b, true), (c, true), (d, false), (e, false)]
        );
        assert_eq!(comings.drop_gone(), None);
        while comings.step(1.0 / 60.0) {}
        assert_eq!(comings.drop_gone(), Some(vec![3, 4]));
        assert_eq!(order(&comings), [(d, false), (e, false)]);
    }
}
