//! 编辑器里会动的：光标滑到新地方、呼吸，选中底色两头跟着滑；原文改了、光标换了一块，每个字从原来画着的地方滑到
//! 新地方——字跟着它在原文里的位置走：打的字淡入、后面的字让开、删掉的往下掉着淡出，块换成原文样子时符号淡入、
//! 收回渲染样子时符号淡出，回车分开的后半截飞到新的一段里；下面的块跟着挪，编辑器的高跟着变。和输入框同一档弹簧、
//! 同一套呼吸（2026-12-15 用户要的「一动就全速、越走越慢」）。位置都相对整篇的左上角（物理像素）。

use std::ops::Range;
use std::time::Duration;

use std::sync::Arc;

use tondo::{CaretBlink, GlyphLook, Painter, PointerShape, Rect, Spring, SpringParams};

use super::pictures::Pictures;
use super::sheet::{Keepsake, Piece, Pointed, Sheet, Stage};
use crate::widget::{Animation, Change, PaintCx};
use crate::widgets::caret_breath::Breath;
use crate::widgets::selection_edges::SelectionEdges;

/// 过渡走了几成按多少档量：看得出的变化才重画。
const STEPS: f32 = 1024.0;
/// 一趟过渡里一个个滑的字（换上的、换下的各算）最多多少字节：大约一整屏。粘贴、删掉一大篇时远处的直接到位。
pub(super) const MORPH_BUDGET: usize = 8192;

pub(super) struct Motion {
    /// 光标露着几成：有焦点、窗口又正用着时露着。
    caret_shown: Spring,
    /// 光标的横坐标、顶边，和它多宽、多高。
    caret: [Spring; 2],
    caret_size: (f32, f32),
    breath: Breath,
    /// 呼吸要的下一次定时：推下一帧时交出去，只交一次。
    wake: Option<Duration>,
    edges: SelectionEdges,
    /// 这一趟过渡走到哪了：0 → 1。
    progress: Spring,
    /// 每块出发时离新地方多远（竖着，往下为正）；都在原地时空着。
    drift: Vec<f32>,
    reach: f32,
    /// 新换上的块，按块的先后。
    arrivals: Vec<Arrival>,
    ghosts: Vec<Ghost>,
    fading: Vec<Fading>,
    folding: Vec<Folding>,
    pictures: Vec<Arriving>,
    /// 指针停在哪个能点的上面。
    pointed: Option<Pointed>,
    height: Spring,
    /// 画的、排的都照它，不直接读弹簧：挪了不到一档不重画。
    painted: Look,
}

/// 一块除了字以外的多浓：旁边画的（列表的点、引用的竖条），和字底下、上面的（行内代码的底、删除线）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shade {
    pub(super) mark: f32,
    pub(super) deco: f32,
}

impl Shade {
    const NONE: Shade = Shade {
        mark: 0.0,
        deco: 0.0,
    };

    fn is_full(self) -> bool {
        self.mark >= 1.0 && self.deco >= 1.0
    }
}

/// 新换上的一块：除了字以外的从多浓开始，动着的字从什么样子出发（按字节排好序）。
struct Arrival {
    piece: usize,
    shade: Shade,
    /// 旁边画的从离新地方多远（竖着，往下为正）的地方跟着字一起滑过来。
    mark_from: f32,
    from: Vec<(usize, Start)>,
    moving: Range<usize>,
}

/// 一个字出发时离新地方多远、多浓。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Start {
    offset: (f32, f32),
    alpha: f32,
}

impl Start {
    /// 本来就在新地方。
    const THERE: Start = Start {
        offset: (0.0, 0.0),
        alpha: 1.0,
    };

    fn at(self, progress: f32) -> GlyphLook {
        let left = 1.0 - progress;
        GlyphLook {
            offset: (
                (self.offset.0 * left).round() as i32,
                (self.offset.1 * left).round() as i32,
            ),
            alpha: self.alpha + (1.0 - self.alpha) * progress,
        }
    }
}

/// 刚到的图：淡入到哪了，画的照 `painted`（按 1/255）。
struct Arriving {
    link: Arc<str>,
    shown: Spring,
    painted: u8,
}

/// 换下去的字：照原来的样子画在原来的地方，淡出；删掉的还往下掉。
struct Ghost {
    kept: Keepsake,
    origin: (f32, f32),
    /// 往下掉多深（照原地淡出的是 0）。
    depth: f32,
}

/// 换下去的一块旁边画的，新的一块不接着画：在原来的地方（上沿在 `top`）从 `alpha` 那么浓淡出。
struct Fading {
    piece: Piece,
    top: f32,
    alpha: f32,
}

/// 正在展开、收起的一处折叠：三角转过去；里面的从标题底下露出来，或者被下面合上来的盖掉。
struct Folding {
    turned: Turned,
    /// 三角这一趟从转到几成开出发。
    from: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    /// 光标多亮（焦点乘呼吸），按 1/255。
    caret: u8,
    /// 光标的横坐标、顶边，选中的两头，按 1/8 像素。
    places: [i32; 4],
    progress: i32,
    height: i32,
}

/// 重排了一回以后算过渡用的。
#[derive(Default)]
pub(super) struct Moved {
    /// 新的每一块原来画着的上沿（已算上正挪着的）；新换上的是 `None`。最后可以多一个：整篇的下沿。
    pub(super) was: Vec<Option<f32>>,
    /// 新换上的块：第几块、每个字（按 [`Piece::glyphs`] 的先后）在原文里的下落。
    pub(super) arrived: Vec<(usize, Vec<Fate>)>,
    pub(super) left: Vec<Left>,
    /// 展开、收起了哪几处折叠。
    pub(super) turned: Vec<Turned>,
}

/// 展开、收起了的一处折叠。
pub(super) struct Turned {
    /// 标题是第几块，它收着的到第几块为止（不含）。
    pub(super) title: usize,
    pub(super) end: usize,
    pub(super) open: bool,
    /// 收起来的那些块，和那时标题的上沿：下面的合上来以前照原样画着。
    pub(super) gone: Option<(Sheet, f32)>,
}

/// 换下去的一块：排好的样子、原来画着的上沿、画着多浓、每个字在原文里的下落。
pub(super) struct Left {
    pub(super) piece: Piece,
    pub(super) top: f32,
    pub(super) shade: Shade,
    pub(super) fates: Vec<Fate>,
}

/// 一个字在原文里的下落。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fate {
    /// 在原文这里（改完以后的位置）。
    At(usize),
    /// 改的时候删掉了。
    Deleted,
    /// 正在拼的字、表格里的字：不一个个跟。
    Loose,
}

impl Motion {
    pub(super) fn new() -> Self {
        let place = || Spring::new(0.0, SpringParams::MOTION);
        Self {
            caret_shown: Spring::new(0.0, SpringParams::FADE),
            caret: [place(), place()],
            caret_size: (0.0, 0.0),
            breath: Breath::new(),
            wake: None,
            edges: SelectionEdges::default(),
            progress: Spring::new(1.0, SpringParams::MOTION),
            drift: Vec::new(),
            reach: 0.0,
            arrivals: Vec::new(),
            ghosts: Vec::new(),
            fading: Vec::new(),
            folding: Vec::new(),
            pictures: Vec::new(),
            pointed: None,
            height: place(),
            painted: Look::default(),
        }
    }

    pub(super) fn show_caret(&mut self, shown: bool, blink: CaretBlink) {
        self.caret_shown.set_target(f64::from(u8::from(shown)));
        match shown {
            true => self.wake = self.breath.restart(blink),
            // 光标淡出，不再为它定时。
            false => {
                self.breath.stop();
                self.wake = None;
            }
        }
    }

    /// 打了字、挪了光标：光标先亮着，过一会儿再呼吸。
    pub(super) fn wake_caret(&mut self, blink: CaretBlink) {
        self.wake = self.breath.restart(blink);
    }

    /// 拖着自动滚：每帧要的定时归自动滚，呼吸先不定时（一个控件只有一个定时，后定的会把先定的挤掉）。松开以后
    /// [`Self::wake_caret`] 重新开始。
    pub(super) fn hold_breath(&mut self) {
        self.wake = None;
    }

    /// 定时到了：开始呼吸、呼吸走一步。
    pub(super) fn breathe(&mut self) {
        self.wake = self.breath.wake();
    }

    /// 光标（最后停的那一道）、选中两头、整篇的高换目标，从下一帧起滑过去。
    pub(super) fn aim(&mut self, caret: Rect, ends: Option<[f32; 2]>, height: f32) {
        let (x, top) = (caret.x as f32, caret.y as f32);
        self.caret_size = (caret.width as f32, caret.height as f32);
        self.edges.aim(ends, self.caret[0].value() as f32);
        self.caret[0].set_target(f64::from(x));
        self.caret[1].set_target(f64::from(top));
        // 变高当场到位：光标到了新的末尾，外面的滚动区这就要滚过去，量出来的得是真的高。变矮了慢慢收。
        let height = f64::from(height);
        match height > self.height.value() {
            true => self.height.jump_to(height),
            false => self.height.set_target(height),
        }
        self.painted = self.look();
    }

    /// 换了排法整篇重排：都直接到位，不从旧排法里的地方飞过来。
    pub(super) fn land(&mut self) {
        for spring in self
            .caret
            .iter_mut()
            .chain([&mut self.height, &mut self.progress])
        {
            spring.jump_to(spring.target());
        }
        self.edges.land();
        self.drift.clear();
        self.arrivals.clear();
        self.ghosts.clear();
        self.fading.clear();
        self.folding.clear();
        self.painted = self.look();
    }

    /// 光标、选中看不见（没焦点）：直接到位，别的照常滑。
    pub(super) fn land_caret(&mut self) {
        for spring in &mut self.caret {
            spring.jump_to(spring.target());
        }
        self.edges.land();
        self.painted = self.look();
    }

    /// 光标上面没排过的块排了出来，整篇跟着往下挪了 `distance`，高成了 `height`：外面的滚动区也跟着挪，看着的不动，
    /// 光标、换下去的字、正变着的高原样接着动。
    pub(super) fn follow(&mut self, distance: f32, height: f32) {
        self.carry(distance);
        self.height.shift(f64::from(height) - self.height.target());
        self.painted = self.look();
    }

    /// 整篇连着外面的滚动区往下挪了 `distance`：光标、换下去的字一起挪，看着不动。
    pub(super) fn carry(&mut self, distance: f32) {
        self.caret[1].shift(f64::from(distance));
        for ghost in &mut self.ghosts {
            ghost.origin.1 += distance;
        }
        for fading in &mut self.fading {
            fading.top += distance;
        }
    }

    /// 选中的那头刚排出来：底色直接铺到那里，不从别处滑过来。
    pub(super) fn land_edges(&mut self) {
        self.edges.land();
        self.painted = self.look();
    }

    /// `pictures` 第 `seen` 次以后交回来的图从头淡入。
    pub(super) fn picture_arrivals(&mut self, pictures: &Pictures, seen: u64) {
        for link in pictures.arrived_since(seen) {
            let mut shown = Spring::new(0.0, SpringParams::FADE);
            shown.set_target(1.0);
            self.pictures.retain(|old| old.link != link);
            self.pictures.push(Arriving {
                link,
                shown,
                painted: 0,
            });
        }
    }

    /// 指针停到了哪个能点的上面；和刚才不一样时返回真（要重画）。
    pub(super) fn point_at(&mut self, pointed: Option<Pointed>) -> bool {
        let before = std::mem::replace(&mut self.pointed, pointed);
        before != pointed
    }

    /// 指针的样子：能点的上面是手，别处是选字的竖线。
    pub(super) fn pointer_shape(&self) -> PointerShape {
        match self.pointed {
            Some(_) => PointerShape::Pointer,
            None => PointerShape::Text,
        }
    }

    /// 第 `piece` 块现在画在离排好的地方多远（下一趟过渡从这里出发）。
    pub(super) fn drift_now(&self, piece: usize) -> f32 {
        self.drift.get(piece).copied().unwrap_or(0.0) * (1.0 - self.progress_now())
    }

    /// 第 `piece` 块现在画着多浓（下一趟过渡从这里接着）。
    pub(super) fn shade_now(&self, piece: usize) -> Shade {
        Shade {
            mark: self.mark(piece).alpha,
            deco: self.deco(piece),
        }
    }

    /// 光标现在画在多高（相对整篇的上沿）：过渡只让它附近的字一个个滑。
    pub(super) fn caret_top(&self) -> f32 {
        self.painted.places[1] as f32 / 8.0
    }

    fn progress_now(&self) -> f32 {
        self.painted.progress as f32 / STEPS
    }

    /// 重排了一回：每块从原来画着的地方出发，每个字从它在原文里那个位置原来画着的地方出发。
    pub(super) fn start(&mut self, sheet: &Sheet, mut moved: Moved) {
        self.turn_folds(moved.turned);
        let mut drift = vec![0.0; moved.was.len()];
        for (index, was) in moved.was.iter().enumerate() {
            if let Some(was) = was {
                drift[index] = was - sheet.top_of(index);
            }
        }
        // 换下去的字原来画在哪，按原文位置排好序。
        let mut olds: Vec<(usize, f32, f32, usize)> = Vec::new();
        for (index, left) in moved.left.iter().enumerate() {
            let Some(((x, y), places)) = left.piece.glyphs() else {
                continue;
            };
            for (place, fate) in places.iter().zip(&left.fates) {
                if let Fate::At(source) = fate {
                    olds.push((*source, x + place.x, left.top + y + place.top, index));
                }
            }
        }
        olds.sort_by_key(|(source, ..)| *source);
        olds.dedup_by_key(|(source, ..)| *source);
        let mut claimed = vec![false; olds.len()];
        // 旁边画的有新的一块接着画。
        let mut continued = vec![false; moved.left.len()];
        let mut arrivals = Vec::with_capacity(moved.arrived.len());
        for (index, fates) in &moved.arrived {
            let piece = sheet.piece(*index);
            let Some(((x, y), places)) = piece.glyphs() else {
                // 表格、分隔线整块淡入。
                arrivals.push(Arrival {
                    piece: *index,
                    shade: Shade::NONE,
                    mark_from: 0.0,
                    from: Vec::new(),
                    moving: 0..0,
                });
                continue;
            };
            let mut from = Vec::new();
            let mut same = None;
            for (place, fate) in places.iter().zip(fates) {
                let Fate::At(source) = fate else {
                    continue;
                };
                let start = match olds.binary_search_by_key(source, |(source, ..)| *source) {
                    Ok(old) => {
                        claimed[old] = true;
                        let (_, old_x, old_y, left) = olds[old];
                        same.get_or_insert(left);
                        Start {
                            offset: (old_x - (x + place.x), old_y - (piece.top() + y + place.top)),
                            alpha: 1.0,
                        }
                    }
                    Err(_) => Start {
                        offset: (0.0, 0.0),
                        alpha: 0.0,
                    },
                };
                if start.alpha < 1.0 || start.offset.0.abs() >= 0.5 || start.offset.1.abs() >= 0.5 {
                    from.push((place.byte, start));
                }
            }
            from.sort_by_key(|(byte, _)| *byte);
            from.dedup_by_key(|(byte, _)| *byte);
            let moving = match (from.first(), from.last()) {
                (Some((first, _)), Some((last, _))) => *first..*last + 1,
                _ => 0..0,
            };
            // 同一块换了样子（有字对得上；字全换了的看是不是就在原来的地方）：前后都有的照原来那么浓接着，不重新淡入，
            // 不然每打一个字都闪一下。这回才有的、整块新出来的淡入。
            let same = same.or_else(|| {
                (moved.left.iter()).position(|left| (left.top - piece.top()).abs() < 0.5)
            });
            let (mut shade, mut mark_from) = (Shade::NONE, 0.0);
            if let Some(same) = same {
                let left = &moved.left[same];
                shade.deco = left.shade.deco;
                if piece.marked_like(&left.piece) {
                    continued[same] = true;
                    shade.mark = left.shade.mark;
                    mark_from = left.top - piece.top();
                }
            }
            arrivals.push(Arrival {
                piece: *index,
                shade,
                mark_from,
                from,
                moving,
            });
        }
        let mut ghosts = Vec::new();
        for left in &moved.left {
            let Some((_, places)) = left.piece.glyphs() else {
                continue;
            };
            let (mut fallen, mut faded) = (Vec::new(), Vec::new());
            for (place, fate) in places.iter().zip(&left.fates) {
                match fate {
                    Fate::Deleted => fallen.push(place.byte),
                    Fate::At(source) => {
                        let found = olds.binary_search_by_key(source, |(source, ..)| *source);
                        if found.is_ok_and(|old| !claimed[old]) {
                            faded.push(place.byte);
                        }
                    }
                    Fate::Loose => {}
                }
            }
            let depth = places.first().map_or(0.0, |place| place.height);
            for (bytes, depth) in [(fallen, depth), (faded, 0.0)] {
                if bytes.is_empty() {
                    continue;
                }
                let kept = left.piece.keep(|byte| bytes.binary_search(&byte).is_ok());
                let Some(kept) = kept else {
                    continue;
                };
                let ((x, y), _) = left.piece.glyphs().expect("刚看过是一段字");
                ghosts.push(Ghost {
                    kept,
                    origin: (x, left.top + y),
                    depth,
                });
            }
        }
        let fading: Vec<Fading> = (moved.left.drain(..).zip(continued))
            .filter(|(left, continued)| !continued && left.piece.is_marked())
            .map(|(left, _)| Fading {
                piece: left.piece,
                top: left.top,
                alpha: left.shade.mark,
            })
            .collect();
        let still = drift.iter().all(|drift| drift.abs() < 0.5)
            && arrivals.iter().all(|arrival| {
                arrival.from.is_empty() && arrival.shade.is_full() && arrival.mark_from.abs() < 0.5
            })
            && ghosts.is_empty()
            && fading.is_empty()
            && self.folding.is_empty();
        self.reach = drift
            .iter()
            .fold(0.0_f32, |reach, drift| reach.max(drift.abs()));
        self.drift = drift;
        self.arrivals = arrivals;
        self.ghosts = ghosts;
        self.fading = fading;
        self.progress = Spring::new(if still { 1.0 } else { 0.0 }, SpringParams::MOTION);
        self.progress.set_target(1.0);
        self.painted = self.look();
    }

    /// 三角都从现在转到的地方出发；还没走完的接着走，又反过来点了的照新的走。
    fn turn_folds(&mut self, turned: Vec<Turned>) {
        let mut folding: Vec<Folding> = Vec::new();
        for turned in turned {
            let from = self.turn(turned.title);
            folding.push(Folding {
                from: from.unwrap_or(f32::from(u8::from(!turned.open))),
                turned,
            });
        }
        for mut going in std::mem::take(&mut self.folding) {
            let title = going.turned.title;
            if folding.iter().all(|new| new.turned.title != title) {
                going.from = self.turn_now(&going);
                folding.push(going);
            }
        }
        self.folding = folding;
    }

    fn turn_now(&self, folding: &Folding) -> f32 {
        let to = f32::from(u8::from(folding.turned.open));
        folding.from + (to - folding.from) * self.progress_now()
    }

    /// 推一帧。只有光标闪了、滑了时只重画光标走过的那一小条。
    pub(super) fn step(&mut self, seconds: f64) -> Animation {
        let mut running = false;
        for spring in self.springs() {
            spring.step(seconds);
            running |= !spring.is_settled();
        }
        let wake = self.wake.take();
        let (before, look) = (self.painted, self.look());
        self.painted = look;
        if self.progress.is_settled() {
            // 过渡走完了：都在排好的地方，不再一块块问。
            self.drift.clear();
            self.arrivals.clear();
            self.ghosts.clear();
            self.fading.clear();
            self.folding.clear();
            self.reach = 0.0;
        }
        let mut arriving = false;
        for picture in &mut self.pictures {
            let shown = (picture.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8;
            arriving |= std::mem::replace(&mut picture.painted, shown) != shown;
        }
        self.pictures.retain(|picture| !picture.shown.is_settled());
        let mut animation = Animation {
            running,
            wake,
            ..Animation::IDLE
        };
        let caret_only = Look {
            caret: 0,
            places: [0, 0, look.places[2], look.places[3]],
            ..look
        } == Look {
            caret: 0,
            places: [0, 0, before.places[2], before.places[3]],
            ..before
        };
        match (look == before && !arriving, caret_only && !arriving) {
            (true, _) => {}
            (false, true) => {
                let [then, now] = [before, look].map(|look| self.caret_edges_in(look));
                animation.repaint = Some(Rect::from_edges(
                    then[0].min(now[0]).floor() as i32,
                    then[1].min(now[1]).floor() as i32,
                    then[2].max(now[2]).ceil() as i32,
                    then[3].max(now[3]).ceil() as i32,
                ));
            }
            (false, false) => animation.change = Change::PAINT,
        }
        if look.height != before.height {
            animation.change |= Change::LAYOUT;
        }
        animation
    }

    fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        [&mut self.caret_shown, &mut self.progress, &mut self.height]
            .into_iter()
            .chain(&mut self.caret)
            .chain(self.pictures.iter_mut().map(|picture| &mut picture.shown))
            .chain(self.edges.springs())
    }

    fn look(&self) -> Look {
        let eighths = |spring: &Spring| (spring.value() * 8.0).round() as i32;
        let alpha = self.caret_shown.value().clamp(0.0, 1.0) * f64::from(self.breath.alpha());
        let [start, end] = self.edges.places();
        Look {
            caret: (alpha * 255.0).round() as u8,
            places: [eighths(&self.caret[0]), eighths(&self.caret[1]), start, end],
            progress: (self.progress.value().clamp(0.0, 1.0) as f32 * STEPS).round() as i32,
            height: self.height.value().round() as i32,
        }
    }

    pub(super) fn height(&self) -> f32 {
        self.painted.height as f32
    }

    /// 光标多亮：露着几成，再乘上呼吸到哪了。
    pub(super) fn caret_alpha(&self) -> f32 {
        f32::from(self.painted.caret) / 255.0
    }

    /// 光标这一帧画成的那一道：左、上、右、下（相对整篇的左上角，落在小数像素上）。
    pub(super) fn caret_edges(&self) -> [f32; 4] {
        self.caret_edges_in(self.painted)
    }

    fn caret_edges_in(&self, look: Look) -> [f32; 4] {
        let (left, top) = (look.places[0] as f32 / 8.0, look.places[1] as f32 / 8.0);
        let (width, height) = self.caret_size;
        [left, top, left + width, top + height]
    }

    pub(super) fn selection_edges(&self) -> &SelectionEdges {
        &self.edges
    }

    /// 画正收进折叠里的那些块（`sheet` 是收好以后的整篇，画在 `area` 里）。
    pub(super) fn paint_folding(
        &self,
        sheet: &Sheet,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        area: Rect,
    ) {
        for Folding { turned, .. } in &self.folding {
            if let Some((gone, title_top)) = &turned.gone {
                let place = (turned.title, turned.end);
                sheet.paint_folding(painter, cx, area, (gone, *title_top), place, self);
            }
        }
    }

    /// 画换下去的字、它们旁边的符号（`sheet` 是换好以后的整篇，画在 `area` 里）。
    pub(super) fn paint_ghosts(
        &self,
        sheet: &Sheet,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        area: Rect,
    ) {
        let progress = self.progress_now();
        for fading in &self.fading {
            let alpha = fading.alpha * (1.0 - progress);
            sheet.paint_mark_of(&fading.piece, painter, cx, area, fading.top, alpha);
        }
        for ghost in &self.ghosts {
            let fall = ghost.depth * progress * progress;
            let at = (
                area.x + ghost.origin.0.round() as i32,
                area.y + (ghost.origin.1 + fall).round() as i32,
            );
            (ghost.kept).paint(painter, cx.text, &cx.theme.palette, at, 1.0 - progress);
        }
    }

    fn arrival(&self, piece: usize) -> Option<&Arrival> {
        self.arrivals
            .binary_search_by_key(&piece, |arrival| arrival.piece)
            .ok()
            .map(|index| &self.arrivals[index])
    }
}

impl Stage for Motion {
    fn drift(&self, piece: usize) -> i32 {
        self.drift_now(piece).round() as i32
    }

    fn reach(&self) -> i32 {
        (self.reach * (1.0 - self.progress_now())).ceil() as i32
    }

    fn mark(&self, piece: usize) -> GlyphLook {
        let start = self.arrival(piece).map(|arrival| Start {
            offset: (0.0, arrival.mark_from),
            alpha: arrival.shade.mark,
        });
        start.unwrap_or(Start::THERE).at(self.progress_now())
    }

    fn deco(&self, piece: usize) -> f32 {
        let from = self
            .arrival(piece)
            .map_or(1.0, |arrival| arrival.shade.deco);
        from + (1.0 - from) * self.progress_now()
    }

    fn moving(&self, piece: usize) -> Range<usize> {
        self.arrival(piece)
            .map_or(0..0, |arrival| arrival.moving.clone())
    }

    fn glyph(&self, piece: usize, byte: usize) -> GlyphLook {
        let start = self.arrival(piece).and_then(|arrival| {
            let found = arrival.from.binary_search_by_key(&byte, |(byte, _)| *byte);
            found.ok().map(|index| arrival.from[index].1)
        });
        start.unwrap_or(Start::THERE).at(self.progress_now())
    }

    fn picture(&self, link: &str) -> f32 {
        let arriving = self.pictures.iter().find(|picture| *picture.link == *link);
        arriving.map_or(1.0, |picture| f32::from(picture.painted) / 255.0)
    }

    fn pointed(&self) -> Option<Pointed> {
        self.pointed
    }

    fn turn(&self, title: usize) -> Option<f32> {
        let folding = (self.folding.iter()).find(|folding| folding.turned.title == title)?;
        Some(self.turn_now(folding))
    }

    fn until(&self, piece: usize) -> Option<usize> {
        let folding = self.folding.iter().map(|folding| &folding.turned);
        let showing = folding.filter(|one| one.open && one.title < piece && piece < one.end);
        showing.map(|one| one.end).min()
    }
}

/// 测试看过渡这一帧到哪了。
#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub(crate) struct MotionProbe {
    pub(crate) progress: f32,
    /// 光标的横坐标、顶边：（画在哪，要到哪）。
    pub(crate) caret: [(f32, f32); 2],
    /// 离排好的地方最远的那一块现在挪了多少。
    pub(crate) drift: f32,
    /// 新换上的块：第几块、动着的字有几个、其中多少个是淡入的（出发时看不见）、多少个是滑过来的。
    pub(crate) arrivals: Vec<(usize, usize, usize, usize)>,
    /// 换下去的字：几批往下掉的、几批原地淡出的。
    pub(crate) ghosts: (usize, usize),
    /// 选中的开头、结尾那两道边：（画在哪，要到哪）。
    pub(crate) selection: Option<[(f32, f32); 2]>,
}

#[cfg(test)]
impl Motion {
    pub(crate) fn probe(&self) -> MotionProbe {
        let progress = self.progress_now();
        let drift = (0..self.drift.len())
            .map(|piece| self.drift_now(piece).abs())
            .fold(0.0, f32::max);
        let arrivals = self
            .arrivals
            .iter()
            .map(|arrival| {
                let fading = arrival
                    .from
                    .iter()
                    .filter(|(_, start)| start.alpha < 1.0)
                    .count();
                let sliding = arrival.from.len() - fading;
                (arrival.piece, arrival.from.len(), fading, sliding)
            })
            .collect();
        let falling = self.ghosts.iter().filter(|ghost| ghost.depth > 0.0).count();
        MotionProbe {
            progress,
            caret: [0, 1].map(|axis| {
                (
                    self.painted.places[axis] as f32 / 8.0,
                    self.caret[axis].target() as f32,
                )
            }),
            drift,
            arrivals,
            ghosts: (falling, self.ghosts.len() - falling),
            selection: self.edges.probe(),
        }
    }
}
