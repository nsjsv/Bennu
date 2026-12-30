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
    /// 改的那几行下面的，从哪个字节起：整行上下挪，挪得都一样，不一个字一个字记。
    below: Option<(usize, Start)>,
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
            below: None,
            progress: Spring::new(1.0, SpringParams::MOTION),
            ghosts: Vec::new(),
            area: None,
            painted: Look::default(),
        };
        typing.painted = typing.look();
        typing
    }

    /// `text`（拼着的拼音在 `preedit`）由 `retype` 换成 `shown`：只看两头没变的那几段，中间换掉的就是删的、打的。
    ///
    /// 没改的行排得和原来一样，只会整行上下挪：一个个看的只有改了的行、本来就各动各的字，一万行里打一个字不用全看。
    pub(super) fn typed(
        &mut self,
        text: &mut Paragraph,
        preedit: Option<Range<usize>>,
        shown: &str,
        retype: impl FnOnce(&mut Paragraph),
    ) {
        let before = text.text();
        let (old_len, new_len) = (before.len(), shown.len());
        let head = common_prefix(before, shown);
        let tail = common_suffix(&before[head..], &shown[head..]);
        let removed = head..old_len - tail;
        let added_end = new_len - tail;
        let preedit = preedit.unwrap_or_default();
        let fallen = text.glyphs(removed.clone(), |byte| !preedit.contains(&byte));
        let moving = [self.from.first(), self.from.last(), self.below.as_ref()];
        let (first, last) = (moving.into_iter().flatten())
            .fold((removed.start, removed.end), |(first, last), (byte, _)| {
                (first.min(*byte), last.max(*byte))
            });
        let lines = text.line_at(first).start..text.line_at(last).end;
        let mut earlier = text.places_in(lines.clone());
        earlier.sort_by_key(|place| place.byte);
        let height = text.height();
        retype(text);
        let end = lines.end + new_len - old_len;
        let sunk = text.height() - height;
        let mut area = self.area;
        // 再往下的行跟着挪多少，从正画着的地方出发。
        let lag = self.drawn(lines.end + 1).offset.1 - sunk;
        let below = (end < new_len && lag.abs() >= 0.5).then_some((
            end + 1,
            Start {
                offset: (0.0, lag),
                alpha: 1.0,
            },
        ));
        if let Some((byte, _)) = below {
            let pad = text.line_height();
            let path = Rect::from_edges(
                -pad.ceil() as i32,
                (text.row_at(byte).start + lag.min(0.0) - pad).floor() as i32,
                (text.width() + pad).ceil() as i32,
                (text.height() + lag.max(0.0) + pad).ceil() as i32,
            );
            area = Some(area.map_or(path, |area| area.union(path)));
        }
        if !fallen.is_empty() {
            let mut fall = Spring::new(0.0, SpringParams::FADE);
            fall.set_target(1.0);
            let depth = text.line_height();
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
            byte if byte >= added_end => Some(byte + old_len - new_len),
            _ => None,
        };
        let mut from = Vec::new();
        for place in text.places_in(lines.start..end) {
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
        self.below = below;
        self.area = area;
        self.progress = Spring::new(0.0, SpringParams::MOTION);
        self.progress.set_target(1.0);
        self.painted = self.look();
    }

    /// 字整段重排了（应用改了值、换了字号）：都停下，掉着的不掉了。
    pub(super) fn land(&mut self) {
        self.from.clear();
        self.below = None;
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
            self.below = None;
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
        let own = self.from.binary_search_by_key(&byte, |(byte, _)| *byte);
        let start = match (own, self.below) {
            (Ok(index), _) => self.from[index].1,
            (Err(_), Some((first, start))) if byte >= first => start,
            (Err(_), _) => Start::AT_REST,
        };
        start.at(progress)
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
        // 离露出来的地方比挪得最远的还远的，这一帧怎么挪都看不见：回车以后下面一万行都在动，也只问眼前这几行。
        let farthest = (self.from.iter().chain(&self.below))
            .fold(0.0_f32, |far, (_, start)| far.max(start.offset.1.abs()))
            + text.overhang();
        let clip = painter.clip();
        let [top, bottom] = [clip.y, clip.bottom()].map(|edge| (edge - origin.1) as f32);
        let near = text.letters_in(top - farthest..bottom + farthest);
        let first = self.from.first().or(self.below.as_ref());
        let last = match (self.from.last(), self.below) {
            (_, Some(_)) => near.end,
            (Some((last, _)), None) => near.end.min(*last + 1),
            (None, None) => 0,
        };
        let moving = first.map_or(0, |(first, _)| near.start.max(*first))..last;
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

#[cfg(test)]
#[path = "text_input_typing_tests.rs"]
mod tests;
