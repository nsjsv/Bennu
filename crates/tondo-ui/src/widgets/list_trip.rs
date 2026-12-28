//! 条目换位置时一个条目的这一趟（[`super::motion`]）：怎么走，从哪个口底下出来，这一帧走到哪、多浓。

use std::collections::HashMap;

use tondo::{Rect, Spring, SpringParams};

use super::motion::Seat;
use crate::element::Key;

/// 淡出在这一趟的前一半（按弹簧的进度，前一半走得快），淡入在后一半。
const HALFWAY: f64 = 0.5;
/// 淡入走到这么多就满了，位置接着走完：弹簧越走越慢，最后一成拖得最长，那段里淡的那一点看不出，却每帧都
/// 要把淡着的条目整块重画（展开文件夹时 4K 一帧多画 5 百万像素，2026-12-15 量）。
const FADED: f64 = 0.9;
/// 抽屉里的一行缩到上面那一行底下几成高就完全看不见：两行的字不叠在一起。
const TUCKED: f64 = 0.5;

/// 一个条目这一趟怎么走。
pub(super) enum Path {
    /// 占的那一格从 `from`（画成 `shown` 那么浓）滑到、变到 `to`（没有就是该在的地方），浓度回到满的。
    Slide {
        from: Rect,
        shown: f32,
        to: Option<Rect>,
    },
    /// 前一半左上角从 `from`（画成多浓）走 `drift` 那一段、淡出，原来没画的没有这一段；后一半从该在的
    /// 地方往回 `drift` 那么远的地方走过来、淡入，往外走的（`arrives` 是假）没有这一段。
    Fade {
        from: Option<((i32, i32), f32)>,
        drift: (i32, i32),
        arrives: bool,
    },
}

impl Path {
    /// 走到了 `progress`：占哪一格、多浓。`target` 是该在的地方。
    fn at(&self, progress: f64, target: Rect) -> (Rect, f32) {
        let sized = |(x, y): (i32, i32)| Rect::new(x, y, target.width, target.height);
        let shifted = |rect: Rect, (x, y): (i32, i32), part: f64| {
            let by = |delta: i32| (f64::from(delta) * part).round() as i32;
            rect.translate(by(x), by(y))
        };
        match *self {
            Path::Slide { from, shown, to } => {
                let to = to.unwrap_or(target);
                let mix = |from: i32, to: i32| {
                    (f64::from(from) + (f64::from(to) - f64::from(from)) * progress).round() as i32
                };
                (
                    Rect::from_edges(
                        mix(from.x, to.x),
                        mix(from.y, to.y),
                        mix(from.right(), to.right()),
                        mix(from.bottom(), to.bottom()),
                    ),
                    shown + (1.0 - shown) * (progress / FADED).clamp(0.0, 1.0) as f32,
                )
            }
            Path::Fade { from, drift, .. } if progress < HALFWAY => {
                let out = progress / HALFWAY;
                match from {
                    Some((from, shown)) => {
                        (shifted(sized(from), drift, out), shown * (1.0 - out as f32))
                    }
                    None => (target, 0.0),
                }
            }
            Path::Fade {
                drift,
                arrives: true,
                ..
            } => {
                let into = (progress - HALFWAY) / (1.0 - HALFWAY);
                let back = (-drift.0, -drift.1);
                let shown = (progress - HALFWAY) / (FADED - HALFWAY);
                (shifted(target, back, 1.0 - into), shown.min(1.0) as f32)
            }
            Path::Fade { from, drift, .. } => (
                from.map_or(target, |(from, _)| shifted(sized(from), drift, 1.0)),
                0.0,
            ),
        }
    }
}

/// 抽屉口：里面的条目在它上面的那一截看不见。
#[derive(Clone, Copy)]
pub(super) enum Mouth {
    /// 列表：从哪一行底下出来、缩回它底下。那一行自己也在走，口是它这一帧的底边；没画它（在看得见的上面、前面没有行）
    /// 就是内容的顶。行矮，缩进去一点就整行淡掉。
    Row(Option<Key>),
    /// 网格：展开的那层底的上边从哪走到哪（内容里的高度，物理像素）。一格高，从口上裁掉。
    Band { from: f64, to: f64 },
}

/// 一个条目这一帧占哪一格、这一趟走到多浓、抽屉口底下还露着几成、上面裁掉多少（物理像素）。
pub(super) struct Spot {
    pub(super) slot: Rect,
    pub(super) shown: f32,
    pub(super) clear: f32,
    pub(super) cut: i32,
    /// 从它底下出来的，口在多高：它的底边；它自己还缩在别的行底下时是那一行的口。
    pub(super) edge: i32,
}

impl Spot {
    /// 停在该在的地方。
    pub(super) fn resting(slot: Rect) -> Self {
        Self {
            slot,
            shown: 1.0,
            clear: 1.0,
            cut: 0,
            edge: slot.bottom(),
        }
    }

    pub(super) fn placed(self, key: Key, seat: Seat) -> Placed {
        Placed {
            key,
            seat,
            slot: self.slot,
            shown: self.shown,
            clear: self.clear,
            held: true,
        }
    }
}

/// 一个条目的这一趟。
pub(super) struct Trip {
    path: Path,
    pub(super) mouth: Option<Mouth>,
    pub(super) progress: Spring,
}

impl Trip {
    pub(super) fn new(path: Path, mouth: Option<Mouth>) -> Self {
        let mut progress = Spring::new(0.0, SpringParams::REARRANGE);
        progress.set_target(1.0);
        Self {
            path,
            mouth,
            progress,
        }
    }

    /// 这一帧走到哪：`target` 是该在的地方，`edges` 是前面摆好的各行的口（[`Spot::edge`]）。
    pub(super) fn spot(&self, target: Rect, edges: &HashMap<Key, i32>) -> Spot {
        let progress = self.progress.value();
        let (slot, shown) = self.path.at(progress, target);
        let hidden = |edge: f64| (edge - f64::from(slot.y)).max(0.0);
        let resting = Spot::resting(slot);
        match self.mouth {
            Some(Mouth::Row(row)) => {
                let mouth = row.and_then(|row| edges.get(&row).copied()).unwrap_or(0);
                let tucked = 1.0 - hidden(f64::from(mouth)) / f64::from(slot.height) / TUCKED;
                Spot {
                    shown,
                    clear: tucked.clamp(0.0, 1.0) as f32,
                    edge: mouth.max(slot.bottom()),
                    ..resting
                }
            }
            Some(Mouth::Band { from, to }) => Spot {
                shown,
                cut: hidden(from + (to - from) * progress).round() as i32,
                ..resting
            },
            None => Spot { shown, ..resting },
        }
    }
}

/// 上次排版画了的一个条目：在那时的顺序里排第几、在内容里占哪一格、多浓（见 [`Spot`]）。
pub(super) struct Placed {
    pub(super) key: Key,
    pub(super) seat: Seat,
    pub(super) slot: Rect,
    pub(super) shown: f32,
    pub(super) clear: f32,
    /// 节点还在树上：那次排版以后又描述过的，可能已经把它连同里面的内容拿掉了。
    pub(super) held: bool,
}
