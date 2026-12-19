//! 打字时字的动作（2026-12-15 用户要的「一动就全速、越走越慢」那套手感）：新打出来的字在该在的地方淡入；改的
//! 地方前后挪了位置的字从正画着的地方滑到新地方，和光标同一档弹簧、一起到；删掉的字往下掉着淡出。拼字时换掉的
//! 拼音不算删，不掉。位置都在字的坐标里（物理像素，相对整段字的左上角）。

use std::ops::Range;

use tondo::{
    Color, GlyphLook, GlyphPlace, Glyphs, Painter, Paragraph, Rect, Spring, SpringParams,
    TextSystem,
};

pub(super) struct Typing {
    /// 这一趟动的、淡的字从什么样子出发，按显示内容里的字节排好序；不在里面的照常画。
    from: Vec<(usize, Start)>,
    /// 0 → 1：从出发的样子到该在的样子。
    progress: Spring,
    ghosts: Vec<Ghost>,
    /// 动着的字（连掉着的）走过的地方：只重画这一块。都停了清掉。
    area: Option<Rect>,
    /// 画的照它，不直接读弹簧：弹簧挪了看不出时不重画，整面重画也画成一样。
    painted: Look,
}

/// 一个字出发时离新地方多远（物理像素）、多浓。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Start {
    offset: (f32, f32),
    alpha: f32,
}

impl Start {
    const AT_REST: Start = Start {
        offset: (0.0, 0.0),
        alpha: 1.0,
    };

    /// 走了 `progress` 成时的样子。
    fn at(self, progress: f32) -> Start {
        let left = 1.0 - progress;
        Start {
            offset: (self.offset.0 * left, self.offset.1 * left),
            alpha: self.alpha + (1.0 - self.alpha) * progress,
        }
    }
}

/// 删掉的字：照删之前排的样子往下掉一行高、淡掉。
struct Ghost {
    glyphs: Glyphs,
    /// 0 → 1：掉了几成。往下挪按它的平方，起步像被重力拽着越掉越快。
    fall: Spring,
    depth: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Look {
    /// 走了几成，按 1/1024。
    progress: i32,
    /// 每个掉着的字往下挪了几像素、多浓（按 1/255）。
    ghosts: Vec<(i32, u8)>,
}

const STEPS: f32 = 1024.0;

impl Typing {
    pub(super) fn new() -> Self {
        let mut typing = Self {
            from: Vec::new(),
            progress: Spring::new(1.0, SpringParams::MOTION),
            ghosts: Vec::new(),
            area: None,
            painted: Look::default(),
        };
        typing.painted = typing.look();
        typing
    }

    /// 字从 `old`（拼着的拼音在 `preedit`）改成了 `new`：只看两头没变的那几段，中间换掉的就是删的、打的。
    pub(super) fn typed(
        &mut self,
        old: &Paragraph,
        preedit: Option<Range<usize>>,
        new: &Paragraph,
    ) {
        let (before, after) = (old.text(), new.text());
        let head = common_prefix(before, after);
        let tail = common_suffix(&before[head..], &after[head..]);
        let removed = head..before.len() - tail;
        let added_end = after.len() - tail;
        let preedit = preedit.unwrap_or_default();
        let fallen = old.glyphs(|byte| removed.contains(&byte) && !preedit.contains(&byte));
        let mut area = self.area;
        if !fallen.is_empty() {
            let mut fall = Spring::new(0.0, SpringParams::FADE);
            fall.set_target(1.0);
            let depth = new.line_height();
            for place in fallen.places() {
                let path = reach(place, (0.0, 0.0)).union(reach(place, (0.0, depth)));
                area = Some(area.map_or(path, |area| area.union(path)));
            }
            self.ghosts.push(Ghost {
                glyphs: fallen,
                fall,
                depth,
            });
        }
        // 换掉以后的字在原来那段字里是哪个字节；新打的没有。
        let source = |byte: usize| match byte {
            byte if byte < head => Some(byte),
            byte if byte >= added_end => Some(byte + before.len() - after.len()),
            _ => None,
        };
        let mut earlier = old.places();
        earlier.sort_by_key(|place| place.byte);
        let mut from = Vec::new();
        for place in new.places() {
            let start = match source(place.byte) {
                None => Start {
                    offset: (0.0, 0.0),
                    alpha: 0.0,
                },
                Some(byte) => {
                    let Ok(index) = earlier.binary_search_by_key(&byte, |place| place.byte) else {
                        continue;
                    };
                    let (was, drawn) = (earlier[index], self.drawn(byte));
                    Start {
                        offset: (
                            was.x + drawn.offset.0 - place.x,
                            was.top + drawn.offset.1 - place.top,
                        ),
                        alpha: drawn.alpha,
                    }
                }
            };
            if start.offset.0.abs() < 0.5 && start.offset.1.abs() < 0.5 && start.alpha >= 1.0 {
                continue;
            }
            let path = reach(place, (0.0, 0.0)).union(reach(place, start.offset));
            area = Some(area.map_or(path, |area| area.union(path)));
            from.push((place.byte, start));
        }
        from.sort_by_key(|(byte, _)| *byte);
        from.dedup_by_key(|(byte, _)| *byte);
        self.from = from;
        self.area = area;
        self.progress = Spring::new(0.0, SpringParams::MOTION);
        self.progress.set_target(1.0);
        self.painted = self.look();
    }

    /// 字整段重排了（应用改了值、换了字号）：都停下，掉着的不掉了。
    pub(super) fn land(&mut self) {
        self.from.clear();
        self.ghosts.clear();
        self.area = None;
        self.progress.jump_to(1.0);
        self.painted = self.look();
    }

    /// 推一帧。返回还动不动、这一帧要重画的地方（字的坐标；看得出的都没变是 `None`）。
    pub(super) fn step(&mut self, seconds: f64) -> (bool, Option<Rect>) {
        self.progress.step(seconds);
        for ghost in &mut self.ghosts {
            ghost.fall.step(seconds);
        }
        self.ghosts.retain(|ghost| !ghost.fall.is_settled());
        let look = self.look();
        let changed = (look != self.painted).then_some(self.area).flatten();
        self.painted = look;
        let running = !self.progress.is_settled() || !self.ghosts.is_empty();
        if !running {
            self.from.clear();
            self.area = None;
        }
        (running, changed)
    }

    fn look(&self) -> Look {
        Look {
            progress: (self.progress.value().clamp(0.0, 1.0) as f32 * STEPS).round() as i32,
            ghosts: self
                .ghosts
                .iter()
                .map(|ghost| {
                    let fall = ghost.fall.value().clamp(0.0, 1.0) as f32;
                    (
                        (ghost.depth * fall * fall).round() as i32,
                        ((1.0 - fall) * 255.0).round() as u8,
                    )
                })
                .collect(),
        }
    }

    /// 字节 `byte` 开头的字正画成什么样子。
    fn drawn(&self, byte: usize) -> Start {
        let progress = self.painted.progress as f32 / STEPS;
        match self.from.binary_search_by_key(&byte, |(byte, _)| *byte) {
            Ok(index) => self.from[index].1.at(progress),
            Err(_) => Start::AT_REST,
        }
    }

    /// 画字：动着的按走到的样子，掉着的照删之前的地方往下挪。段落的左上角在 `origin`。
    pub(super) fn draw(
        &self,
        text: &Paragraph,
        painter: &mut Painter,
        system: &mut TextSystem,
        origin: (i32, i32),
        color: Color,
    ) {
        let moving = match (self.from.first(), self.from.last()) {
            (Some((first, _)), Some((last, _))) => *first..*last + 1,
            _ => 0..0,
        };
        text.draw_with(painter, system, origin, &[color], moving, |byte| {
            let Start { offset, alpha } = self.drawn(byte);
            GlyphLook {
                offset: (offset.0.round() as i32, offset.1.round() as i32),
                alpha,
            }
        });
        for (ghost, (fall, alpha)) in self.ghosts.iter().zip(&self.painted.ghosts) {
            let faded = color.with_alpha(color.a * f32::from(*alpha) / 255.0);
            ghost
                .glyphs
                .draw(painter, system, (origin.0, origin.1 + fall), &[faded]);
        }
    }

    #[cfg(test)]
    pub(super) fn probe(&self) -> TypingProbe {
        let moving = self
            .from
            .iter()
            .map(|(byte, _)| {
                let Start { offset, alpha } = self.drawn(*byte);
                (
                    *byte,
                    (offset.0.round() as i32, offset.1.round() as i32),
                    alpha,
                )
            })
            .filter(|(_, offset, alpha)| *offset != (0, 0) || *alpha < 1.0)
            .collect();
        TypingProbe {
            progress: self.painted.progress as f32 / STEPS,
            falling: self.ghosts.len(),
            moving,
        }
    }
}

/// 测试看打字的动作这一帧到哪了。
#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct TypingProbe {
    /// 走了几成。
    pub(crate) progress: f32,
    /// 几批删掉的字在往下掉。
    pub(crate) falling: usize,
    /// 没在原地或没全显出来的字：字节、离新地方挪了多少、多浓。
    pub(crate) moving: Vec<(usize, (i32, i32), f32)>,
}

/// 一个字挪了 `offset` 时可能画到的地方：字形还没光栅化不知道多大，上下左右各放一行高（和记字形时一样估）。
fn reach(place: GlyphPlace, offset: (f32, f32)) -> Rect {
    let pad = place.height.ceil();
    let (x, top) = (place.x + offset.0, place.top + offset.1);
    Rect::from_edges(
        (x - pad).floor() as i32,
        (top - pad).floor() as i32,
        (x + place.width + pad).ceil() as i32,
        (top + place.height + pad).ceil() as i32,
    )
}

/// 两段字开头一样的有几个字节（落在字和字之间）。
fn common_prefix(a: &str, b: &str) -> usize {
    a.char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((at, _), _)| at)
}

/// 两段字结尾一样的有几个字节（落在字和字之间）。
fn common_suffix(a: &str, b: &str) -> usize {
    a.chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum()
}
