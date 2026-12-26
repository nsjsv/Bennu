//! 编辑器排好的样子跟上文章和光标：每一段排成一块（一段字照原文排、只露出光标碰着的符号；代码块、表格、分隔线渲染好
//! 或光标在里面时照原文；单独显示的行），改了一处、光标挪了以后
//! 对着新的分段一块块看，没变的留着（只挪位置），变了的重排；留下的、换上的、换下去的交给过渡（`editor_motion.rs`）。

use std::ops::Range;

use tondo::{TextChange, TextSystem};

use super::document::{Block, Document, Splice};
use super::draft::DraftState;
use super::editor::MarkdownEditor;
use super::editor_motion::{Fate, Left, Moved, MORPH_BUDGET};
use super::pictures::Pictures;
use super::segments::{find, Found, Segment};
use super::sheet::{Form, Piece, Shaper, Sheet};
use super::styles::{html_look, live_look, source_look, LiveMap, Reveal};

/// 原文改了以后，原来第几个字节的字现在在哪：普通的改动照改的那一处挪（改掉的没了）；拖着挪了一段字的，那段字整段
/// 搬过去、中间的让开（改原文时是一整截换掉，字却该飞过去，不是删了再淡入）。
pub(super) enum Shift {
    Change(TextChange),
    /// 原来 `from` 那段字挪到了原来的第 `to` 个字节那里。
    Move {
        from: Range<usize>,
        to: usize,
    },
}

impl Shift {
    fn map(&self, at: usize) -> Option<usize> {
        match self {
            Shift::Change(change) if at < change.start => Some(at),
            Shift::Change(change) if at >= change.start + change.removed => {
                Some(at - change.removed + change.inserted)
            }
            Shift::Change(_) => None,
            Shift::Move { from, to } => {
                let len = from.len();
                Some(match at {
                    at if from.contains(&at) && *to > from.end => at - from.start + to - len,
                    at if from.contains(&at) => at - from.start + to,
                    at if (from.end..*to).contains(&at) => at - len,
                    at if (*to..from.start).contains(&at) => at + len,
                    at => at,
                })
            }
        }
    }
}

/// 改了一处换掉的块不超过两倍这么多就都当场排好，再多只排光标前后各这么多块，别的等露出来再排。
const AT_ONCE: usize = 32;

/// 排好的样子：排法、整篇、每一块排的是什么（没排的块该排什么）。
pub(super) struct Laid {
    pub(super) form: Form,
    pub(super) sheet: Sheet,
    entries: Vec<Entry>,
}

/// 排好的一块是什么。
#[derive(Clone, Debug)]
struct Entry {
    shows: Shows,
    /// 文章改了、它排的已经不对了：`shows` 还是改之前的（旧的下标、旧的原文位置）。
    stale: bool,
    /// 排它时正在拼的字插在这一块原文的第几个字节（光标处）、多长。
    preedit: Option<(usize, usize)>,
    /// 藏了符号的一段字：显示的字和原文怎么对上。
    map: Option<LiveMap>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Shows {
    /// 一段字照原文排、藏了符号；光标在里面时记着它碰着哪些符号。
    Live(usize, Option<Reveal>),
    Rendered(usize),
    Source(usize),
    Line(Range<usize>),
    /// 一段 HTML 照原文排。
    Html(Range<usize>),
}

impl Laid {
    pub(super) fn new(form: Form) -> Self {
        Self {
            form,
            sheet: Sheet::new(form),
            entries: Vec::new(),
        }
    }

    /// 第 `index` 块藏了符号的话，显示的字和原文怎么对上（没排过的没有）。
    pub(super) fn map(&self, index: usize) -> Option<&LiveMap> {
        self.entries.get(index)?.map.as_ref()
    }

    /// 第 `index` 块是文章的哪一块排好的；照原文排的（正在改的代码、表格，HTML）没有。
    pub(super) fn block(&self, index: usize) -> Option<usize> {
        match self.entries.get(index)?.shows {
            Shows::Live(block, _) | Shows::Rendered(block) => Some(block),
            Shows::Source(_) | Shows::Line(_) | Shows::Html(_) => None,
        }
    }

    /// 露着的那一截到了 `shown`，马上要滚到的是第 `goal` 块：没排的排好（[`Sheet::unfold`]）。
    pub(super) fn unfold(
        &mut self,
        shown: Range<f32>,
        goal: usize,
        text: &mut TextSystem,
        from: &Script<'_>,
    ) -> Option<f32> {
        let mut shaper = Shaper::new(text, from.pictures, self.form);
        let entries = &mut self.entries;
        self.sheet.unfold(shown, Some(goal), &mut |block| {
            lay(&mut shaper, from, &mut entries[block])
        })
    }

    /// 第 `block` 块上下各 `reach` 远没排的排好（[`Sheet::unfold_around`]）。
    pub(super) fn unfold_around(
        &mut self,
        block: usize,
        reach: f32,
        text: &mut TextSystem,
        from: &Script<'_>,
    ) -> bool {
        let mut shaper = Shaper::new(text, from.pictures, self.form);
        let entries = &mut self.entries;
        self.sheet.unfold_around(block, reach, &mut |block| {
            lay(&mut shaper, from, &mut entries[block])
        })
    }

    /// 原文改了一处（`change`），文章里的块换了几块（`splice`）：排过的跟着挪下标、挪位置，改到的作废。
    pub(super) fn forget(&mut self, change: &TextChange, splice: &Splice) {
        let replaced = change.replaced();
        let moved = |at: usize| at - change.removed + change.inserted;
        for entry in self.entries.iter_mut().filter(|entry| !entry.stale) {
            match &mut entry.shows {
                Shows::Live(block, _) | Shows::Rendered(block) | Shows::Source(block) => {
                    match *block {
                        index if index < splice.removed.start => {}
                        index if index >= splice.removed.end => {
                            *block = index - splice.removed.len() + splice.added;
                        }
                        _ => entry.stale = true,
                    }
                }
                Shows::Line(range) | Shows::Html(range) => match range {
                    range if range.end < replaced.start => {}
                    range if range.start > replaced.end => {
                        *range = moved(range.start)..moved(range.end);
                    }
                    _ => entry.stale = true,
                },
            }
        }
    }
}

impl<S: 'static> MarkdownEditor<S> {
    /// 要的图到了几张：里面有它们的块重排，图淡入，下面的让开。
    pub(super) fn take_pictures(&mut self, text: &mut TextSystem) {
        let seen = std::mem::replace(&mut self.pictures_seen, self.pictures.revision());
        self.motion.picture_arrivals(&self.pictures, seen);
        if let Some(laid) = &mut self.laid {
            for (index, entry) in laid.entries.iter_mut().enumerate() {
                entry.stale |= laid.sheet.piece(index).outdated(&self.pictures, seen);
            }
        }
        let held = self.laid.as_ref().and_then(|laid| laid.sheet.held());
        self.relay(text, None, held);
        self.aim();
    }

    /// 对着现在的分段一块块看：没变的留着，变了的重排，有过渡就交给它（整篇头一回排的不动）。`synced` 是刚才原文里的
    /// 字怎么挪的和文章换掉的块。`held` 是要在窗口里停住不动的那一块（[`Sheet::held`]），没有的话谁变高了都往下推。返回
    /// 重排了没有。
    pub(super) fn relay(
        &mut self,
        text: &mut TextSystem,
        synced: Option<(&Shift, &Splice)>,
        held: Option<(usize, f32)>,
    ) -> bool {
        let Some(laid) = &mut self.laid else {
            return false;
        };
        let state = self.draft.state();
        let document = &state.document;
        let reveal_at = self.reveal_at;
        let from = Script {
            state: &state,
            pictures: &self.pictures,
            reveal_at,
        };
        let want = |index: usize| match &self.segments[index] {
            Segment::Block(block) => match &document.blocks()[*block] {
                Block::Text { kind, content, .. } if document.html(*block).is_none() => {
                    let lines = document.lines(*block);
                    let reveal = (lines.start <= reveal_at && reveal_at <= lines.end).then(|| {
                        let source = &state.edit.text()[lines.clone()];
                        Reveal::of(*kind, &content.inline, source, reveal_at - lines.start)
                    });
                    Shows::Live(*block, reveal)
                }
                _ if self.shown == Some(index) => Shows::Source(*block),
                _ => Shows::Rendered(*block),
            },
            Segment::Line(range) => Shows::Line(range.clone()),
            Segment::Html { lines, .. } => Shows::Html(lines.clone()),
        };
        let start = |shows: &Shows| segment_range(shows, &state).start;
        // 正在拼的字只插在光标所在那一段里：它变了那一块也要重排。
        let caret = state.edit.cursor();
        let (composing, near_caret) = match find(document, &self.segments, caret) {
            Found::In(index) => (Some(index), index),
            Found::Between(before, after) => (None, before.or(after).unwrap_or(0)),
        };
        let preedit = |index: usize, wanted: &Shows| match Some(index) == composing {
            true => preedit_in(&state, &segment_range(wanted, &state)),
            false => None,
        };
        let same = |entry: &Entry, index: usize| {
            let wanted = want(index);
            !entry.stale && entry.shows == wanted && entry.preedit == preedit(index, &wanted)
        };
        // 两头没变的一长串原样留着（长文章里打一个字只动中间一两块），只对中间那一截。
        let (old_count, count) = (laid.entries.len(), self.segments.len());
        let head = (0..old_count.min(count))
            .take_while(|&index| same(&laid.entries[index], index))
            .count();
        if head == old_count && head == count {
            return false;
        }
        let tail = (1..=old_count.min(count) - head)
            .take_while(|&back| same(&laid.entries[old_count - back], count - back))
            .count();
        let first_time = laid.entries.is_empty();
        let drift = |at: usize, piece: &Piece| piece.top() + self.motion.drift_now(at);
        let mut was: Vec<Option<f32>> = Vec::with_capacity(count);
        was.extend((0..head).map(|at| Some(drift(at, laid.sheet.piece(at)))));
        let tail_was: Vec<Option<f32>> = (old_count - tail..old_count)
            .map(|at| Some(drift(at, laid.sheet.piece(at))))
            .collect();
        let old_pieces = laid.sheet.take(head..old_count - tail);
        let old_entries: Vec<Entry> = laid.entries.drain(head..old_count - tail).collect();
        let mut pieces = Vec::with_capacity(count - head - tail);
        let mut entries = Vec::with_capacity(count - head - tail);
        let (mut arrived, mut left) = (Vec::new(), Vec::new());
        let leaving = |at: usize, piece: Piece, entry: Entry| {
            let left = Left {
                top: drift(at, &piece),
                shade: self.motion.shade_now(at),
                fates: Vec::new(),
                piece,
            };
            (left, entry)
        };
        let mut old = (head..)
            .zip(old_pieces.into_iter().zip(old_entries))
            .peekable();
        for index in head..count - tail {
            let wanted = want(index);
            let place = start(&wanted);
            while let Some((_, (_, entry))) = old.peek() {
                if same(entry, index) {
                    let (at, (piece, entry)) = old.next().expect("刚看过有");
                    was.push(Some(drift(at, &piece)));
                    pieces.push(piece);
                    entries.push(entry);
                    break;
                }
                // 作废的、排在这一段前面的、和这一段同一处起头（换了样子）的都换下去。
                if !(entry.stale || start(&entry.shows) <= place) {
                    break;
                }
                let (at, (piece, entry)) = old.next().expect("刚看过有");
                left.push(leaving(at, piece, entry));
            }
            if head + entries.len() == index + 1 {
                continue;
            }
            pieces.push(blank(&laid.form, document, &wanted));
            entries.push(Entry {
                preedit: preedit(index, &wanted),
                shows: wanted,
                stale: false,
                map: None,
            });
            arrived.push(index);
            was.push(None);
        }
        // 光标那块总是当场排好（光标画在哪要问它）；头一回、粘贴一大篇时别的等露出来再排。
        let at_once = match (first_time, arrived.len() <= 2 * AT_ONCE) {
            (true, _) => 0,
            (false, true) => usize::MAX,
            (false, false) => AT_ONCE,
        };
        arrived.retain(|index| index.abs_diff(near_caret) <= at_once);
        let mut shaper = Shaper::new(text, &self.pictures, laid.form);
        for index in &arrived {
            pieces[index - head] = lay(&mut shaper, &from, &mut entries[index - head]);
        }
        for (at, (piece, entry)) in old {
            left.push(leaving(at, piece, entry));
        }
        was.extend(tail_was);
        laid.entries.splice(head..head, entries);
        laid.sheet.put(head, pieces);
        if first_time {
            return true;
        }
        let distance = held.map_or(0.0, |held| laid.sheet.hold(held));
        self.motion.carry(distance);
        for was in was.iter_mut().flatten() {
            *was += distance;
        }
        for (left, _) in &mut left {
            left.top += distance;
        }
        // 一个个滑的字只要离光标最近的一屏左右：粘贴、删掉一大篇时远处的直接到位（反正看不见），不为几百万个字算。
        let near = self.motion.caret_top();
        let sheet = &laid.sheet;
        let arrived = nearest(arrived, near, |index| {
            let piece = sheet.piece(*index);
            (piece.top(), piece.height(), piece.len())
        })
        .into_iter()
        .map(|index| {
            let fates = fates(sheet.piece(index), &laid.entries[index], &state, None);
            (index, fates)
        })
        .collect();
        left.retain(|(left, _)| left.piece.is_laid());
        let left = nearest(left, near, |(left, _)| {
            (left.top, left.piece.height(), left.piece.len())
        })
        .into_iter()
        .map(|(left, entry)| Left {
            fates: fates(&left.piece, &entry, &state, synced),
            ..left
        })
        .collect();
        let moved = Moved {
            was,
            arrived,
            left,
            ..Moved::default()
        };
        self.motion.start(&laid.sheet, moved);
        true
    }
}

/// 离 `near`（相对整篇的上下位置）最近的那些块，字加起来不超过 [`MORPH_BUDGET`] 个字节，按原来的先后。`place` 给出
/// 一块画在哪（上沿）、多高、有多少字节。最近的那一块总在里面，再长也一样。
fn nearest<T>(items: Vec<T>, near: f32, place: impl Fn(&T) -> (f32, f32, usize)) -> Vec<T> {
    let mut order: Vec<(f32, usize, usize)> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let (top, height, len) = place(item);
            let distance = (top - near).max(near - (top + height)).max(0.0);
            (distance, len, index)
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut keep = vec![false; items.len()];
    let mut spent = 0;
    for (_, len, index) in order {
        if spent > 0 && spent + len > MORPH_BUDGET {
            break;
        }
        keep[index] = true;
        spent += len;
    }
    items
        .into_iter()
        .zip(keep)
        .filter_map(|(item, keep)| keep.then_some(item))
        .collect()
}

/// 这一段占原文的哪里。
fn segment_range(shows: &Shows, state: &DraftState) -> Range<usize> {
    match shows {
        Shows::Live(block, _) | Shows::Rendered(block) | Shows::Source(block) => {
            state.document.lines(*block)
        }
        Shows::Line(range) | Shows::Html(range) => range.clone(),
    }
}

/// 光标在 `range` 里的话，正在拼的字插在这一块的第几个字节、多长。
fn preedit_in(state: &DraftState, range: &Range<usize>) -> Option<(usize, usize)> {
    let caret = state.edit.cursor();
    state
        .edit
        .preedit()
        .filter(|_| range.start <= caret && caret <= range.end)
        .map(|preedit| (caret - range.start, preedit.text.len()))
}

/// 照什么排：文章，和按原文哪个位置露出符号。
pub(super) struct Script<'a> {
    pub(super) state: &'a DraftState,
    pub(super) pictures: &'a Pictures,
    pub(super) reveal_at: usize,
}

/// 还没排的一块，按估的高占着地方。
fn blank(form: &Form, document: &Document, shows: &Shows) -> Piece {
    match shows {
        Shows::Live(block, _) | Shows::Rendered(block) | Shows::Source(block) => {
            Piece::guess(form, &document.blocks()[*block])
        }
        Shows::Line(range) | Shows::Html(range) => Piece::guess_line(form, range.len()),
    }
}

/// 排一块；一段字藏了符号的，显示的字和原文怎么对上记在 `entry` 上。
fn lay(shaper: &mut Shaper<'_>, from: &Script<'_>, entry: &mut Entry) -> Piece {
    let state = from.state;
    let (document, source) = (&state.document, state.edit.text());
    let composing = state
        .edit
        .preedit()
        .and_then(|preedit| entry.preedit.map(|(at, _)| (at, preedit.text.as_str())));
    match &entry.shows {
        Shows::Live(index, reveal) => {
            let (block, range) = (&document.blocks()[*index], document.lines(*index));
            let Block::Text { kind, content, .. } = block else {
                return Piece::rendered(shaper, block);
            };
            let caret = reveal.as_ref().map(|_| from.reveal_at - range.start);
            let preedit = composing.map(|(_, text)| text);
            let look = live_look(*kind, &content.inline, &source[range], caret, preedit);
            let piece = Piece::live(shaper, block, &look);
            entry.map = Some(look.map);
            piece
        }
        // 折叠在编辑器里总是展开的：收着的字没法改。
        Shows::Rendered(block) => Piece::rendered(shaper, &document.blocks()[*block]).turned(true),
        Shows::Source(index) => {
            let (block, range) = (&document.blocks()[*index], document.lines(*index));
            let look = source_look(Some(block), &source[range], composing);
            Piece::source(shaper, &look)
        }
        Shows::Line(range) => {
            let look = source_look(None, &source[range.clone()], composing);
            Piece::source(shaper, &look)
        }
        Shows::Html(range) => {
            let look = html_look(&source[range.clone()], composing);
            Piece::source(shaper, &look)
        }
    }
}

/// 排好的一块里每个字（按 [`Piece::glyphs`] 的先后）在原文里的下落。作废的那块按改之前的文章看（它的块在
/// `synced` 换掉的那几块里），再照改的那一处换到改完的位置。
fn fates(
    piece: &Piece,
    entry: &Entry,
    state: &DraftState,
    synced: Option<(&Shift, &Splice)>,
) -> Vec<Fate> {
    let Some((_, places)) = piece.glyphs() else {
        return Vec::new();
    };
    let (block, origin): (Option<&Block>, usize) = match (&entry.shows, entry.stale, synced) {
        (
            Shows::Live(index, _) | Shows::Rendered(index) | Shows::Source(index),
            true,
            Some((_, splice)),
        ) => match splice.gone.get(index.wrapping_sub(splice.removed.start)) {
            Some((block, lines)) => (Some(block), lines.start),
            None => return vec![Fate::Loose; places.len()],
        },
        (Shows::Live(index, _) | Shows::Rendered(index) | Shows::Source(index), _, _) => (
            Some(&state.document.blocks()[*index]),
            state.document.lines(*index).start,
        ),
        (Shows::Line(range) | Shows::Html(range), _, _) => (None, range.start),
    };
    let shift = synced.filter(|_| entry.stale).map(|(shift, _)| shift);
    places
        .iter()
        .map(|place| {
            let local = match (&entry.shows, block) {
                // 藏了符号的一段：拼着的字不跟，后面的往前挪回来，再照显示的字对回原文。
                (Shows::Live(..), _) => {
                    let Some(map) = &entry.map else {
                        return Fate::Loose;
                    };
                    let byte = match entry.preedit {
                        Some((at, len)) => {
                            let start = map.shown(at);
                            match place.byte {
                                byte if (start..start + len).contains(&byte) => return Fate::Loose,
                                byte if byte >= start + len => byte - len,
                                byte => byte,
                            }
                        }
                        None => place.byte,
                    };
                    map.source(byte)
                }
                (
                    Shows::Rendered(_),
                    Some(Block::Text { content, .. } | Block::Code { content, .. }),
                ) => content.inline.source_at(place.byte),
                (Shows::Rendered(_), _) => return Fate::Loose,
                _ => match entry.preedit {
                    Some((at, len)) if (at..at + len).contains(&place.byte) => return Fate::Loose,
                    Some((at, len)) if place.byte >= at + len => place.byte - len,
                    _ => place.byte,
                },
            };
            let at = origin + local;
            match shift.map(|shift| shift.map(at)) {
                None => Fate::At(at),
                Some(Some(at)) => Fate::At(at),
                Some(None) => Fate::Deleted,
            }
        })
        .collect()
}
