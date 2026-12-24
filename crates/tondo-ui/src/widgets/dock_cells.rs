//! 停靠栏的各格各占多高：先各给头加最小内容那么高，剩下的按份额分；栏矮得连最小的都放不下时平分。来了一格从零撑开，
//! 没了的在原地收到零，别的格跟着让开、补上；拖缝改的份额直接照着排，缝跟着指针走。

use tondo::{Spring, SpringParams};

use super::comings::Comings;

/// 一格：叠在里面的面板（名字、应用认的值）、正显示的那个、份额。
#[derive(Clone, PartialEq)]
pub(super) struct Cell<T> {
    pub(super) tabs: Vec<(String, T)>,
    pub(super) active: T,
    pub(super) portion: f32,
}

impl<T: PartialEq> Cell<T> {
    pub(super) fn holds(&self, panel: &T) -> bool {
        self.tabs.iter().any(|(_, held)| held == panel)
    }
}

/// 一格排在哪（物理像素，离栏的顶多远）、头多高、至少多高。
#[derive(Clone, Copy, Debug)]
pub(super) struct Placed {
    pub(super) top: f32,
    pub(super) height: f32,
    pub(super) header: f32,
    pub(super) least: f32,
}

/// 栏里能排的地方（物理像素）：多高、头多高、内容至少多高、格间的缝多粗。
#[derive(Clone, Copy)]
pub(super) struct Room {
    pub(super) height: f32,
    pub(super) header: f32,
    pub(super) least_content: f32,
    pub(super) seam: f32,
}

pub(super) struct Stand<T> {
    pub(super) cell: Cell<T>,
    /// 这一格有没有头。
    pub(super) headed: bool,
    /// 占剩下的高的几成；各格合起来是一。和撑开的那根弹簧同一种，一起动、一起到。
    share: Spring,
}

pub(super) struct Cells<T> {
    stands: Comings<Stand<T>>,
    /// 下一个新来的格子的 key。
    fresh: u64,
}

impl<T: PartialEq> Cells<T> {
    /// 头一次描述时就在的几格。
    pub(super) fn here(cells: Vec<(Cell<T>, bool)>) -> Self {
        let fresh = cells.len() as u64;
        let stands = cells.into_iter().map(Stand::new);
        let mut cells = Self {
            stands: Comings::here((0..fresh).zip(stands)),
            fresh,
        };
        cells.share(Spring::jump_to);
        cells
    }

    /// 换成这几格。装着同一个面板的认作原来那一格，挪到别的格前面去的算新来的。返回有没有要动的。
    pub(super) fn turn_to(&mut self, cells: Vec<(Cell<T>, bool)>) -> bool {
        let seats = self.stands.seats();
        let mut matched = 0;
        let mut fresh = self.fresh;
        let mut now = Vec::with_capacity(cells.len());
        for (cell, headed) in cells {
            let holds_one = |stand: &Stand<T>| {
                let tabs = &stand.cell.tabs;
                tabs.iter().any(|(_, panel)| cell.holds(panel))
            };
            let same = (matched..seats.len()).find(|index| holds_one(&seats[*index].what));
            let key = match same {
                Some(index) => {
                    matched = index + 1;
                    seats[index].key
                }
                None => {
                    fresh += 1;
                    fresh - 1
                }
            };
            now.push((key, Stand::new((cell, headed))));
        }
        self.fresh = fresh;
        let there = |cells: &Self| -> Vec<u64> {
            let there = cells.stands.seats().iter().filter(|seat| !seat.leaving);
            there.map(|seat| seat.key).collect()
        };
        let before = there(self);
        let moving = self.stands.turn_to(now, |stand, now| {
            stand.cell = now.cell;
            stand.headed = now.headed;
        });
        match there(self) == before {
            true => self.share(Spring::jump_to),
            false => self.share(Spring::set_target),
        }
        moving
    }

    /// 各格的份额变了的，用 `turn` 换到新的。
    fn share(&mut self, turn: impl Fn(&mut Spring, f64)) {
        let there = self.stands.seats().iter().filter(|seat| !seat.leaving);
        let whole: f32 = there.map(|seat| seat.what.cell.portion).sum();
        for seat in self.stands.seats_mut() {
            let share = match seat.leaving {
                true => 0.0,
                false => f64::from(seat.what.cell.portion / whole),
            };
            if seat.what.share.target() != share {
                turn(&mut seat.what.share, share);
            }
        }
    }

    /// 每一格，连正在收起的：key、它自己（正在收起的是 `None`）。
    pub(super) fn seats(&self) -> impl Iterator<Item = (u64, Option<&Stand<T>>)> {
        let seats = self.stands.seats().iter();
        seats.map(|seat| (seat.key, (!seat.leaving).then_some(&seat.what)))
    }

    /// 收完了的拿掉（[`Comings::drop_gone`]）。
    pub(super) fn drop_gone(&mut self) -> Option<Vec<usize>> {
        self.stands.drop_gone()
    }

    /// 现在这一刻每一格排在哪（连正在收起的），里面按多高排：正在撑开的按撑开以后的，不边撑开边重排。
    pub(super) fn placed(&self, room: Room) -> Vec<(Placed, f32)> {
        let now = self.place(room, |open, stand| (open, stand.share.value() as f32));
        let settled = self.place(room, |_, stand| {
            let share = stand.share.target() as f32;
            (f32::from(u8::from(share > 0.0)), share)
        });
        let ends = settled.into_iter().zip(self.stands.seats());
        now.into_iter()
            .zip(ends)
            .map(|(cell, (settled, seat))| {
                let whole = match !seat.leaving && seat.open() < 1.0 {
                    true => settled.height.max(cell.height),
                    false => cell.height,
                };
                (cell, whole)
            })
            .collect()
    }

    /// 边一律取整，挨着的格子之间不漏缝。
    fn place(&self, room: Room, at: impl Fn(f32, &Stand<T>) -> (f32, f32)) -> Vec<Placed> {
        let least = |stand: &Stand<T>| match stand.headed {
            true => room.header + room.least_content,
            false => room.least_content,
        };
        let looks: Vec<(f32, f32, &Stand<T>)> = self
            .stands
            .seats()
            .iter()
            .map(|seat| {
                let (open, share) = at(seat.open(), &seat.what);
                (open, share, &seat.what)
            })
            .collect();
        // 前面一格都还没撑开的，前面没有缝。
        let mut ahead = 0.0_f32;
        let seams: Vec<f32> = looks
            .iter()
            .map(|(open, ..)| {
                let seam = room.seam * open * ahead.min(1.0);
                ahead += open;
                seam
            })
            .collect();
        let available = room.height - seams.iter().sum::<f32>();
        let spare = available - looks.iter().map(|look| look.0 * least(look.2)).sum::<f32>();
        // 几根弹簧停下的先后差一点，这时合起来不正好是一。
        let shares: f32 = looks.iter().map(|look| look.1).sum();
        let mut edge = 0.0;
        looks
            .iter()
            .zip(seams)
            .map(|((open, share, stand), seam)| {
                edge += seam;
                let top = edge.round();
                edge += match spare > 0.0 {
                    true => open * least(stand) + spare * share / shares,
                    false => available * open / ahead,
                };
                Placed {
                    top,
                    height: edge.round() - top,
                    header: least(stand) - room.least_content,
                    least: least(stand),
                }
            })
            .collect()
    }

    pub(super) fn is_settled(&self) -> bool {
        let mut seats = self.stands.seats().iter();
        self.stands.is_settled() && seats.all(|seat| seat.what.share.is_settled())
    }

    /// 推一帧。返回这之前在不在动。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        let moving = !self.is_settled();
        self.stands.step(seconds);
        for seat in self.stands.seats_mut() {
            seat.what.share.step(seconds);
        }
        moving
    }
}

impl<T> Stand<T> {
    fn new((cell, headed): (Cell<T>, bool)) -> Self {
        Self {
            cell,
            headed,
            share: Spring::new(0.0, SpringParams::REARRANGE),
        }
    }
}
