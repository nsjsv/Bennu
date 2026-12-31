//! 排好的一行字怎么记下来：用哪几个字形、各摆在哪，排好以后就不变，备一次存在那一行上；画的时候画法一样、挨着的字形一起
//! 记一步，不每帧一个字一个字地查、一个字一个字地记。

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use cosmic_text::{LayoutGlyph, SwashImage};

use crate::glyph::Glyph;
use crate::scene::Command;
use crate::text::LineBox;
use crate::{Color, Painter, Rect};

/// 备好的一行，和排出来的字形一一对应。
pub(crate) struct GlyphRun {
    glyphs: Box<[Placed]>,
    /// 各个字形照排好的宽占到哪，左右一起看：最左、最右。
    outer: (i32, i32),
    /// 最靠左的右边、最靠右的左边：这两头都露着，就一个都没藏住。
    inner: (i32, i32),
    overlaps: OnceLock<bool>,
}

/// 一个字形离这一行左边、基线多远；字体找不到的没有字形。
pub(crate) struct Placed {
    pub(crate) at: (i32, i32),
    pub(crate) glyph: Option<Arc<Glyph>>,
}

impl GlyphRun {
    /// `laid` 是排出来的，`glyphs` 是照它备好的。
    pub(crate) fn new(laid: &[LayoutGlyph], glyphs: Box<[Placed]>) -> Self {
        let (mut outer, mut inner) = ((i32::MAX, i32::MIN), (i32::MAX, i32::MIN));
        for (left, right) in laid.iter().map(advance) {
            outer = (outer.0.min(left), outer.1.max(right));
            inner = (inner.0.min(right), inner.1.max(left));
        }
        Self {
            glyphs,
            outer,
            inner,
            overlaps: OnceLock::new(),
        }
    }

    /// 第 `range` 个字形。
    pub(crate) fn glyphs(&self, range: &Range<u32>) -> impl Iterator<Item = &Glyph> {
        (self.part(range).iter()).filter_map(|placed| placed.glyph.as_deref())
    }

    /// 第 `range` 个里有像素的（空格没有），和像素占的那块（相对这一行的左边、基线）；还没光栅化的这时光栅化。
    pub(crate) fn images(
        &self,
        range: &Range<u32>,
    ) -> impl Iterator<Item = (Rect, &Glyph, &SwashImage)> {
        self.part(range).iter().filter_map(|placed| {
            let glyph = placed.glyph.as_deref()?;
            let image = glyph.image()?;
            let frame = Rect::new(
                placed.at.0 + image.placement.left,
                placed.at.1 - image.placement.top,
                image.placement.width as i32,
                image.placement.height as i32,
            );
            (!frame.is_empty()).then_some((frame, glyph, image))
        })
    }

    fn part(&self, range: &Range<u32>) -> &[Placed] {
        &self.glyphs[range.start as usize..range.end as usize]
    }

    /// 有没有两个字形的像素左右叠着（斜体、挨得紧的字母）：叠着的要先画进一层才能一起淡。
    pub(crate) fn overlaps(&self) -> bool {
        *self.overlaps.get_or_init(|| {
            let mut sides: Vec<(i32, i32)> = self
                .images(&(0..self.glyphs.len() as u32))
                .map(|(frame, ..)| (frame.x, frame.right()))
                .collect();
            sides.sort_unstable();
            sides.windows(2).any(|pair| pair[1].0 < pair[0].1)
        })
    }
}

/// 一个字形照排好的宽左右占到哪（相对这一行的左边，往外取整）。
fn advance(glyph: &LayoutGlyph) -> (i32, i32) {
    let left = glyph.x.floor() as i32;
    (left, left + glyph.w.ceil() as i32)
}

/// 一个字形怎么画：站在哪一行上，这一行（段落）的左上角在哪，什么颜色。
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct GlyphPaint {
    pub(crate) line: LineBox,
    pub(crate) origin: (i32, i32),
    pub(crate) color: Color,
}

/// 挨着的几个画法一样的字形：第几个到第几个，左右占到哪（画布坐标）。
struct Stretch {
    range: Range<u32>,
    paint: GlyphPaint,
    sides: (i32, i32),
}

impl Stretch {
    fn record(self, painter: &mut Painter, run: &Arc<GlyphRun>) {
        let GlyphPaint {
            line,
            origin,
            color,
        } = self.paint;
        let top = origin.1 as f32 + line.top;
        let pad = line.spread();
        let reach = Rect::from_edges(
            self.sides.0,
            top.floor() as i32 - pad,
            self.sides.1,
            (top + line.height).ceil() as i32 + pad,
        );
        painter.record(
            reach,
            Command::Glyphs {
                origin: (origin.0, origin.1 + line.baseline.round() as i32),
                run: Arc::clone(run),
                range: self.range,
                color,
            },
        );
    }
}

/// 记站在 `line` 上的一行 `glyphs`（整行，或者它开头的一截；`run` 是这一行备好的），每个字按它所在的段（排的时候记在字形上）
/// 取 `colors` 里的颜色，没分段的都是第 0 段。
pub(crate) fn record_line(
    painter: &mut Painter,
    glyphs: &[LayoutGlyph],
    run: &Arc<GlyphRun>,
    (line, origin): (LineBox, (i32, i32)),
    colors: &[Color],
) {
    if glyphs.is_empty() {
        return;
    }
    let paint = |color| GlyphPaint {
        line,
        origin,
        color,
    };
    let (clip, pad) = (painter.clip(), line.spread());
    let shows_whole = glyphs.len() == run.glyphs.len()
        && origin.0 + run.inner.0 + pad > clip.x
        && origin.0 + run.inner.1 - pad < clip.right();
    // 界面上的字几乎都是这样。一屏上千个字，每帧一个个地看左右露不露，画字的时间一半花在这上面。
    if shows_whole && colors.iter().all(|color| *color == colors[0]) {
        let whole = Stretch {
            range: 0..glyphs.len() as u32,
            paint: paint(colors[0]),
            sides: (origin.0 + run.outer.0 - pad, origin.0 + run.outer.1 + pad),
        };
        return whole.record(painter, run);
    }
    record_row(painter, glyphs, run, |_, glyph| {
        Some(paint(colors[glyph.metadata.min(colors.len() - 1)]))
    });
}

/// 记 `glyphs`（同 [`record_line`]），`paint` 说第几个怎么画，不画的没有。左右露不出来的不记：一行可以有几十万个字。
pub(crate) fn record_row(
    painter: &mut Painter,
    glyphs: &[LayoutGlyph],
    run: &Arc<GlyphRun>,
    mut paint: impl FnMut(usize, &LayoutGlyph) -> Option<GlyphPaint>,
) {
    let clip = painter.clip();
    let mut stretch: Option<Stretch> = None;
    for (index, glyph) in glyphs.iter().enumerate() {
        let shown = paint(index, glyph).and_then(|paint| {
            // 字形还没光栅化，不知道多大：左右各放一行的高度估它会画到哪。
            let pad = paint.line.spread();
            let (left, right) = advance(glyph);
            let sides = (paint.origin.0 + left - pad, paint.origin.0 + right + pad);
            (sides.0 < clip.right() && sides.1 > clip.x).then_some((paint, sides))
        });
        let index = index as u32;
        match (&mut stretch, shown) {
            (Some(stretch), Some((paint, sides)))
                if stretch.range.end == index && stretch.paint == paint =>
            {
                stretch.range.end = index + 1;
                stretch.sides.0 = stretch.sides.0.min(sides.0);
                stretch.sides.1 = stretch.sides.1.max(sides.1);
            }
            (_, Some((paint, sides))) => {
                let next = Stretch {
                    range: index..index + 1,
                    paint,
                    sides,
                };
                if let Some(done) = stretch.replace(next) {
                    done.record(painter, run);
                }
            }
            (_, None) => {}
        }
    }
    if let Some(last) = stretch {
        last.record(painter, run);
    }
}

#[cfg(test)]
#[path = "glyph_run_tests.rs"]
mod tests;
