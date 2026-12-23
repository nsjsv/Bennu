//! 分成两块的（[`super::Split`]）两边各是什么：两块都在、只剩一块、正收着一块。应用只说现在要哪块；没有了的那块从边上滑出去，
//! 来了的从边上滑进来，另一块一路让开、占满。
//!
//! 按 key 认是不是同一块：关掉前一个窗格，剩下的后一个留在原处占满，不挪到前一块的位置上重建；之后又分成两块、它成了前一块，
//! 滚到的位置、焦点也都还在。

use tondo::{Spring, SpringParams};

use crate::element::{hash_key, Element, Key};
use crate::widget::Change;

/// 树上的一块。
struct Side {
    key: Key,
    /// 应用不要它了，正滑出去。
    shut: bool,
}

pub(super) struct Sides {
    /// 前一块、后一块。滑出去了就没有。
    there: [Option<Side>; 2],
    /// 来来去去的是第几块。
    moving: usize,
    /// 两块都摆开了几成（0–1）。
    open: Spring,
}

/// 第 `index` 块认哪个 key：应用没给的按位置认。
fn key_of<S: 'static>(content: &Element<S>, index: usize) -> Key {
    content.key.unwrap_or_else(|| hash_key(&index))
}

impl Sides {
    pub(super) fn new<S: 'static>(contents: &[Option<Element<S>>; 2]) -> Self {
        let there = [0, 1].map(|index| {
            contents[index].as_ref().map(|content| Side {
                key: key_of(content, index),
                shut: false,
            })
        });
        let both = there.iter().all(Option::is_some);
        Self {
            moving: usize::from(there[0].is_some()),
            there,
            open: Spring::new(f64::from(u8::from(both)), SpringParams::REARRANGE),
        }
    }

    /// 换成应用现在要的，各份内容挪到它该在的那一边。
    pub(super) fn turn_to<S: 'static>(
        &mut self,
        contents: &mut [Option<Element<S>>; 2],
    ) -> Change {
        let staying = self.staying();
        let alone = match contents {
            [Some(first), Some(second)] => {
                let keys = [key_of(first, 0), key_of(second, 1)];
                return self.show_both(keys, staying);
            }
            [Some(content), None] => key_of(content, 0),
            [None, Some(content)] => key_of(content, 1),
            [None, None] => unreachable!("至少有一块"),
        };
        let given = usize::from(contents[0].is_none());
        let seat = match staying {
            Some(index) => index,
            None => (0..2)
                .find(|index| self.key(*index) == Some(alone))
                .unwrap_or(given),
        };
        if seat != given {
            contents.swap(0, 1);
        }
        self.there[seat] = Some(Side {
            key: alone,
            shut: false,
        });
        match &mut self.there[1 - seat] {
            Some(leaving) if !leaving.shut => {
                leaving.shut = true;
                self.moving = 1 - seat;
                self.open.set_target(0.0);
                Change::ANIMATE | Change::LAYOUT
            }
            Some(_) | None => Change::NONE,
        }
    }

    fn show_both(&mut self, keys: [Key; 2], staying: Option<usize>) -> Change {
        let change = match staying {
            // 原来就是两块。
            None => Change::NONE,
            Some(alone) => {
                let seat = (0..2)
                    .find(|index| self.key(alone) == Some(keys[*index]))
                    .unwrap_or(alone);
                let arriving = 1 - seat;
                // 滑出去一半又要它，从半路往回走。
                if (self.moving, self.key(arriving)) != (arriving, Some(keys[arriving])) {
                    self.open.jump_to(0.0);
                }
                self.moving = arriving;
                self.open.set_target(1.0);
                Change::ANIMATE | Change::LAYOUT
            }
        };
        self.there = keys.map(|key| Some(Side { key, shut: false }));
        change
    }

    /// 树上第 `index` 块的 key；没有那一块是 `None`。
    pub(super) fn key(&self, index: usize) -> Option<Key> {
        self.there[index].as_ref().map(|side| side.key)
    }

    /// 只剩一块（另一块没有，或者正滑出去）时是第几块。
    fn staying(&self) -> Option<usize> {
        let kept = |index: &usize| self.there[*index].as_ref().is_some_and(|side| !side.shut);
        let mut kept = (0..2).filter(kept);
        match (kept.next(), kept.next()) {
            (Some(only), None) => Some(only),
            _ => None,
        }
    }

    pub(super) fn has(&self, index: usize) -> bool {
        self.there[index].is_some()
    }

    /// 正滑出去的已经一点不露了：不再有它。
    pub(super) fn drop_shut(&mut self) {
        self.there[self.moving] = None;
    }

    /// 正滑出去的是第几块。
    pub(super) fn shutting(&self) -> Option<usize> {
        let side = self.there[self.moving].as_ref();
        side.is_some_and(|side| side.shut).then_some(self.moving)
    }

    pub(super) fn moving(&self) -> usize {
        self.moving
    }

    /// 收起了几成（0–1）：来去的那一块还有这么多在边外面。
    pub(super) fn away(&self) -> f32 {
        1.0 - self.open.value() as f32
    }

    /// 两块都摆好了：中间的缝能拖。
    pub(super) fn is_open(&self) -> bool {
        self.open.is_settled() && self.open.value() == 1.0
    }

    pub(super) fn is_settled(&self) -> bool {
        self.open.is_settled()
    }

    /// 推一帧；看得出变了是 `true`。停下的那一帧也算：缝从这时起能拖。
    pub(super) fn step(&mut self, seconds: f64) -> bool {
        let before = (self.open.value(), self.open.is_settled());
        self.open.step(seconds);
        before != (self.open.value(), self.open.is_settled())
    }
}
