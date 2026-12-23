//! 一串认 key 的东西来来去去（一排标签、停靠栏的各格）：来了的从零撑开，没了的留在原来的位置收到零，再从这一串里拿掉。
//! 应用只说现在有哪些。

use tondo::{Spring, SpringParams};

use crate::element::Key;

pub(super) struct Seat {
    pub(super) key: Key,
    /// 应用不要它了，正收着。
    pub(super) leaving: bool,
    open: Spring,
}

impl Seat {
    /// 撑开了几成（0–1）。
    pub(super) fn open(&self) -> f32 {
        self.open.value().clamp(0.0, 1.0) as f32
    }

    fn is_gone(&self) -> bool {
        self.leaving && self.open.is_settled()
    }
}

#[derive(Default)]
pub(super) struct Comings {
    seats: Vec<Seat>,
}

impl Comings {
    /// 头一次描述时就在的，不从零长出来。
    pub(super) fn here(keys: impl IntoIterator<Item = Key>) -> Self {
        let seat = |key| Seat {
            key,
            leaving: false,
            open: Spring::new(1.0, SpringParams::REARRANGE),
        };
        Self {
            seats: keys.into_iter().map(seat).collect(),
        }
    }

    /// 现在有的是 `keys`，按这个先后。没了的留在它前面那一个后面。返回有没有要动的。
    pub(super) fn turn_to(&mut self, keys: &[Key]) -> bool {
        let before = std::mem::take(&mut self.seats);
        let mut previous = None;
        let mut leaving = Vec::new();
        let mut there = Vec::new();
        for seat in before {
            let key = seat.key;
            match keys.contains(&key) {
                true => there.push(seat),
                false => leaving.push((previous, seat)),
            }
            previous = Some(key);
        }
        for key in keys {
            let mut seat = match there.iter().position(|seat| seat.key == *key) {
                Some(index) => there.swap_remove(index),
                None => Seat {
                    key: *key,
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

    pub(super) fn seats(&self) -> &[Seat] {
        &self.seats
    }

    /// 收到零了的拿掉。返回原来排第几的留下了；一个都没拿掉时是 `None`。
    pub(super) fn drop_gone(&mut self) -> Option<Vec<usize>> {
        if !self.seats.iter().any(Seat::is_gone) {
            return None;
        }
        let kept = |(index, seat): (usize, &Seat)| (!seat.is_gone()).then_some(index);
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

    fn order(comings: &Comings) -> Vec<(Key, bool)> {
        let seats = comings.seats().iter();
        seats.map(|seat| (seat.key, seat.leaving)).collect()
    }

    /// 没了的留在原来的地方收，几个挨着的先后不变；收完才拿掉。
    #[test]
    fn what_is_gone_shrinks_where_it_was() {
        let [a, b, c, d, e] = [1, 2, 3, 4, 5].map(|each| hash_key(&each));
        let mut comings = Comings::here([a, b, c, d]);
        assert!(comings.turn_to(&[d, e]));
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
