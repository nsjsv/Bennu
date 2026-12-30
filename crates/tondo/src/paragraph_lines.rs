//! 一段字按换行符分开的每一行：塑形一次；换了折行宽只数折成几行、各多宽，每个字摆在哪等有人看那一行时才摆。一篇
//! 长文露在窗口里的只有一小截，拖着改窗口的宽时每一帧都把整篇的字摆一遍，大半时间花在看不见的字上。

use std::cell::OnceCell;
use std::sync::Arc;

use cosmic_text::{BufferLine, FontSystem, LayoutLine, ShapeLine, Wrap};

use crate::glyph_run::GlyphRun;
use crate::text::{Stature, TAB_WIDTH};
use crate::TextSystem;

pub(super) struct Line {
    pub(super) source: BufferLine,
    /// 只数词就知道怎么折的；两个方向的字混着、有别的字号的行没有，要摆出来才知道。
    words: Option<Box<[Word]>>,
    rows: OnceCell<Vec<Row>>,
    /// 字号为 1 时的。
    stature: Stature,
}

/// 折成的一行。
pub(super) struct Row {
    pub(super) laid: LayoutLine,
    /// 头一次画时备好。
    run: OnceCell<Arc<GlyphRun>>,
}

impl Row {
    pub(super) fn run(&self, text: &mut TextSystem) -> &Arc<GlyphRun> {
        self.run.get_or_init(|| text.glyph_run(&self.laid.glyphs))
    }
}

/// 折行时不拆开的一截（一个词、一个汉字、一段空格）多宽。
struct Word {
    width: f32,
    blank: bool,
}

impl Line {
    pub(super) fn new(fonts: &mut FontSystem, mut source: BufferLine, size: f32) -> Self {
        let shape = source.shape(fonts, TAB_WIDTH);
        let (words, stature) = (countable(shape, size), stature(shape));
        Self {
            source,
            words,
            stature,
            rows: OnceCell::new(),
        }
    }

    pub(super) fn stature(&self) -> Stature {
        self.stature
    }

    pub(super) fn shape(&self) -> &ShapeLine {
        self.source.shape_opt().expect("建的时候就塑形了")
    }

    /// 摆好的几行。`size`、`room`（折行宽，没有就不折）换了要先 [`Self::clear`]。
    pub(super) fn rows(&self, size: f32, room: Option<f32>) -> &[Row] {
        self.rows.get_or_init(|| {
            let align = self.source.align();
            let laid = (self.shape()).layout(size, room, Wrap::WordOrGlyph, align, None);
            let row = |laid| Row {
                laid,
                run: OnceCell::new(),
            };
            laid.into_iter().map(row).collect()
        })
    }

    #[cfg(test)]
    pub(super) fn is_laid(&self) -> bool {
        self.rows.get().is_some()
    }

    /// 摆好的作废。
    pub(super) fn clear(&mut self) {
        self.rows.take();
    }

    /// 折成的每一行多宽、（和平常不一样时）多高，按先后报给 `row`。
    pub(super) fn measure(
        &self,
        size: f32,
        room: Option<f32>,
        mut row: impl FnMut(f32, Option<f32>),
    ) {
        match &self.words {
            Some(words) => self.count(words, size, room, |width| row(width, None)),
            None => {
                let laid = self.rows(size, room).iter().map(|row| &row.laid);
                laid.for_each(|laid| row(laid.w, laid.line_height_opt))
            }
        }
    }

    /// 和排版库摆的时候折在同样的地方：词放不下就换行，折行处的空格不算宽，一个词比整行还宽才从字中间断开。
    fn count(&self, words: &[Word], size: f32, room: Option<f32>, mut row: impl FnMut(f32)) {
        let room = room.unwrap_or(f32::INFINITY);
        let mut none = true;
        // 一个字形都没有的不成一行。
        let mut end_row = |start: (usize, usize), end: (usize, usize), width: f32| {
            if start != end {
                none = false;
                row(width);
            }
        };
        // 这一行从第几个词的第几个字形起，到现在多宽，最后那截空格之前多宽。
        let (mut start, mut width, mut before_blank) = ((0, 0), 0.0, 0.0);
        for (at, word) in words.iter().enumerate() {
            if width + word.width <= room || (word.blank && width <= room) {
                if word.blank {
                    before_blank = width;
                }
                width += word.width;
            } else if word.width > room {
                if width > 0.0 {
                    end_row(start, (at, 0), width);
                    (start, width) = ((at, 0), 0.0);
                }
                for (index, glyph) in self.shape().spans[0].words[at].glyphs.iter().enumerate() {
                    let advance = glyph.width(size);
                    if width + advance <= room {
                        width += advance;
                    } else {
                        end_row(start, (at, index), width);
                        (start, width) = ((at, index), advance);
                    }
                }
            } else {
                if width > 0.0 {
                    match at > 0 && words[at - 1].blank {
                        true => end_row(start, (at - 1, 0), before_blank),
                        false => end_row(start, (at, 0), width),
                    }
                }
                (start, width) = match word.blank {
                    true => ((at + 1, 0), 0.0),
                    false => ((at, 0), word.width),
                };
            }
        }
        end_row(start, (words.len(), 0), width);
        // 空行也占一行。
        if none {
            row(0.0);
        }
    }
}

fn stature(shape: &ShapeLine) -> Stature {
    let words = shape.spans.iter().flat_map(|span| &span.words);
    let glyphs = words.flat_map(|word| &word.glyphs);
    glyphs.fold(Stature::default(), |tallest, glyph| {
        tallest.or_taller(Stature {
            ascent: glyph.ascent,
            descent: glyph.descent,
        })
    })
}

/// `shape` 里每个词多宽；光数词不够的是 `None`。
fn countable(shape: &ShapeLine, size: f32) -> Option<Box<[Word]>> {
    let words = match &shape.spans[..] {
        [] => &[],
        [span] if !span.level.is_rtl() => &span.words[..],
        _ => return None,
    };
    let mut glyphs = words.iter().flat_map(|word| &word.glyphs);
    let resized = shape.metrics_opt.is_some() || glyphs.any(|glyph| glyph.metrics_opt.is_some());
    if shape.rtl || resized {
        return None;
    }
    let measured = |word: &cosmic_text::ShapeWord| Word {
        width: word.width(size),
        blank: word.blank,
    };
    Some(words.iter().map(measured).collect())
}
