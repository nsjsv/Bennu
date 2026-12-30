//! 画排好的一篇：只画露在裁剪范围里的块；先画底、符号，再垫选中的底色，最后画字。编辑器过渡时每块往下挪一点、
//! 新换上的块符号淡入、字一个个滑过来（[`Stage`]）；只读的 Markdown 都不动（[`Still`]）。

use std::ops::Range;

use tondo::{Color, GlyphLook, Glyphs, Painter, Rect, TextSystem};

use super::super::insets::Inset;
use super::{Body, Deco, Piece, Run, Sheet, Spot, CHECK_SIZE, CODE_PADDING, FOLD_SIZE, QUOTE_BAR};
use crate::highlight::TokenKind;
use crate::theme::{Corner, Palette, Tone};
use crate::widget::PaintCx;
use crate::widgets::layout::RULE_ALPHA;
use crate::widgets::selection_edges::SelectionEdges;
use crate::widgets::text::{paint_backgrounds, paint_strikes};

/// 指着的链接下面那道线离行底多远（逻辑像素）。
const UNDERLINE_RISE: f32 = 4.0;

/// 画的时候每一块怎么动。
pub(crate) trait Stage {
    /// 第 `piece` 块这一帧往下挪多少（物理像素）。
    fn drift(&self, piece: usize) -> i32;
    /// 挪得最远的一块挪了多远：看哪些块露在裁剪范围里时放宽这么多。
    fn reach(&self) -> i32;
    /// 第 `piece` 块旁边画的（列表的点、引用的竖条、代码块的底、折叠的三角）这一帧离排好的地方多远、多浓。
    fn mark(&self, piece: usize) -> GlyphLook;
    /// 第 `piece` 块字底下、字上面画的（行内代码的底、删除线；表格、分隔线整个）多浓。
    fn deco(&self, piece: usize) -> f32;
    /// 第 `piece` 块里在动的字从第几个字节到第几个字节（只问这几个字），没有是空的。
    fn moving(&self, piece: usize) -> Range<usize>;
    /// 第 `piece` 块里字节 `byte` 开头的字这一帧离排好的地方多远、多浓。
    fn glyph(&self, piece: usize, byte: usize) -> GlyphLook;
    /// `link` 那张图多浓：刚到的淡入。
    fn picture(&self, link: &str) -> f32;
    /// 指针停在哪个能点的上面。
    fn pointed(&self) -> Option<Pointed>;
    /// 指着的、刚指过的链接底下的线：链接从哪到哪、多浓。
    fn underlines(&self) -> impl Iterator<Item = ([Spot; 2], f32)>;
    /// 第 `title` 块折叠标题的三角正转着的话，转到几成开了。
    fn turn(&self, title: usize) -> Option<f32>;
    /// 第 `piece` 块正从折叠里露出来的话，只露到第几块现在的上沿为止。
    fn until(&self, piece: usize) -> Option<usize>;
}

/// 指针停在上面能点的东西。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pointed {
    /// 等着点的图。
    Picture(Spot),
    /// 折叠的标题，第几块。
    Fold(usize),
    /// 点了就打开的链接，从哪到哪。
    Link(Spot, Spot),
}

/// 都不动。
pub(crate) struct Still;

impl Stage for Still {
    fn drift(&self, _piece: usize) -> i32 {
        0
    }

    fn reach(&self) -> i32 {
        0
    }

    fn mark(&self, piece: usize) -> GlyphLook {
        self.glyph(piece, 0)
    }

    fn deco(&self, _piece: usize) -> f32 {
        1.0
    }

    fn moving(&self, _piece: usize) -> Range<usize> {
        0..0
    }

    fn glyph(&self, _piece: usize, _byte: usize) -> GlyphLook {
        GlyphLook {
            offset: (0, 0),
            alpha: 1.0,
        }
    }

    fn picture(&self, _link: &str) -> f32 {
        1.0
    }

    fn pointed(&self) -> Option<Pointed> {
        None
    }

    fn underlines(&self) -> impl Iterator<Item = ([Spot; 2], f32)> {
        std::iter::empty()
    }

    fn turn(&self, _title: usize) -> Option<f32> {
        None
    }

    fn until(&self, _piece: usize) -> Option<usize> {
        None
    }
}

/// 几个字、几张图照排好的样子另存的一份：段落换掉、拖走以后还能照原样画。
#[derive(Clone)]
pub(crate) struct Keepsake {
    pub(super) glyphs: Glyphs,
    /// 每一截字的颜色。
    pub(super) tones: Vec<Tone>,
    pub(super) insets: Vec<Inset>,
}

impl Keepsake {
    pub(crate) fn is_empty(&self) -> bool {
        self.glyphs.is_empty() && self.insets.is_empty()
    }

    /// 每个字、每张图占的地方（相对原来段落的左上角）。
    pub(crate) fn areas(&self) -> impl Iterator<Item = Rect> + '_ {
        let glyphs = self.glyphs.places().map(|place| {
            Rect::from_edges(
                place.x.floor() as i32,
                place.top.floor() as i32,
                (place.x + place.width).ceil() as i32,
                (place.top + place.height).ceil() as i32,
            )
        });
        glyphs.chain(self.insets.iter().map(Inset::rect))
    }

    /// 原来段落的左上角放在 `at`，按 `alpha` 淡。
    pub(crate) fn paint(
        &self,
        painter: &mut Painter,
        text: &mut TextSystem,
        palette: &Palette,
        at: (i32, i32),
        alpha: f32,
    ) {
        let colors: Vec<Color> = (self.tones.iter())
            .map(|tone| {
                let color = palette.tone(*tone);
                color.with_alpha(color.a * alpha)
            })
            .collect();
        self.glyphs.draw(painter, text, at, &colors);
        for inset in &self.insets {
            inset.paint(painter, text, palette, at, alpha, false);
        }
    }
}

impl Sheet {
    /// 和画笔裁剪范围上下相交的块（`origin` 是整篇左上角在画布上的位置，块最多挪 `reach`），字伸出去的那一点也算。
    fn visible(&self, painter: &Painter, origin: (i32, i32), reach: i32) -> Range<usize> {
        let clip = painter.clip();
        let reach = reach + self.overhang().ceil() as i32;
        let top = (clip.y - origin.1 - reach) as f32;
        let bottom = (clip.bottom() - origin.1 + reach) as f32;
        let first = self
            .pieces
            .partition_point(|piece| piece.top + piece.height < top);
        let last = self.pieces.partition_point(|piece| piece.top <= bottom);
        first..last.max(first)
    }

    /// `from..to` 选中的底色在 `shown` 那几块里的每一行的左、上、右、下（相对整篇的左上角），两头滑到哪照 `edges`。
    pub(crate) fn selection_rows(
        &self,
        from: Spot,
        to: Spot,
        shown: Range<usize>,
        stage: &impl Stage,
        edges: &SelectionEdges,
    ) -> Vec<[f32; 4]> {
        let tops = [from, to].map(|spot| self.caret(spot).1 + stage.drift(spot.block) as f32);
        edges.rows(&self.rows(from, to, shown, stage), tops)
    }

    /// `shown` 那几块里和画笔裁剪范围上下相交的字，从哪到哪：一块可以有几万行，看得见的只有几十行。
    fn letters_shown(
        &self,
        shown: Range<usize>,
        painter: &Painter,
        origin: (i32, i32),
        reach: i32,
    ) -> [Spot; 2] {
        let clip = painter.clip();
        let letters = |block: usize| {
            let (piece, down) = (&self.pieces[block], origin.1 as f32);
            let from = (clip.y - reach) as f32 - down - piece.top;
            let to = (clip.bottom() + reach) as f32 - down - piece.top;
            match piece.body() {
                Some(Body::Run(run)) => run.paragraph.letters_in(from - run.at.1..to - run.at.1),
                Some(Body::Table(grid)) => grid.letters_in(from..to),
                Some(Body::Rule) | None => 0..0,
            }
        };
        let (first, last) = (shown.start, shown.end - 1);
        [(first, letters(first).start), (last, letters(last).end)]
            .map(|(block, at)| Spot { block, at })
    }

    /// 画整篇（只画看得见的块）：先画底、符号，再垫 `marks` 那几处和选中的底色，最后画字。`marks` 按看得见的字从哪到哪
    /// 给，`selection` 按看得见的是哪几块给（相对整篇的左上角，选中的每行左、上、右、下，两头可以落在像素中间）。整篇从
    /// `area` 的左上角画起，符号、横线和 `area` 一样宽。
    pub(crate) fn paint(
        &self,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        area: Rect,
        marks: impl FnOnce([Spot; 2]) -> Vec<(Rect, Color)>,
        selection: impl FnOnce(Range<usize>) -> Vec<[f32; 4]>,
        stage: &impl Stage,
    ) {
        let (origin, width) = ((area.x, area.y), area.width);
        let visible = self.visible(painter, origin, stage.reach());
        if visible.is_empty() {
            return;
        }
        let at = |index: usize| {
            let top = self.pieces[index].top.round() as i32;
            (origin.0, origin.1 + top + stage.drift(index))
        };
        let pointed = stage.pointed();
        for index in visible.clone() {
            let (piece, alpha) = (&self.pieces[index], stage.deco(index));
            let Some(body) = piece.body() else {
                continue;
            };
            let painter = &mut self.showing(painter, origin, index, stage);
            match body {
                Body::Run(run) => {
                    let (size, mark) = ((width, piece.height), stage.mark(index));
                    let (x, y) = at(index);
                    let beside = (x + mark.offset.0, y + mark.offset.1);
                    run.paint_mark(painter, cx, beside, size, self.scale, mark.alpha);
                    run.paint_backgrounds(painter, cx, at(index), alpha);
                    if let Some(open) = piece.opened() {
                        let turn = stage.turn(index);
                        let turn = turn.unwrap_or(f32::from(u8::from(open)));
                        let tone = match pointed == Some(Pointed::Fold(index)) {
                            true => Tone::Text,
                            false => Tone::Muted,
                        };
                        let color = cx.theme.palette.tone(tone);
                        let color = color.with_alpha(color.a * mark.alpha);
                        run.paint_triangle(painter, beside, self.scale, turn, color);
                    }
                }
                Body::Table(grid) => grid.paint_under(painter, cx, at(index), alpha),
                Body::Rule => {
                    let line = cx.px(1.0).round().max(1.0) as i32;
                    let (x, top) = at(index);
                    let y = top + ((piece.height as i32 - line) / 2);
                    let color = cx.theme.palette.outline;
                    painter.fill_rect(
                        Rect::new(x, y, width, line),
                        color.faded(RULE_ALPHA * alpha),
                    );
                }
            }
        }
        let letters = self.letters_shown(visible.clone(), painter, origin, stage.reach());
        for (rect, color) in marks(letters) {
            painter.fill_rect(rect.translate(origin.0, origin.1), color);
        }
        let (x, y) = (origin.0 as f32, origin.1 as f32);
        for [left, top, right, bottom] in selection(visible.clone()) {
            painter.fill_rounded_edges(
                [x + left, y + top, x + right, y + bottom],
                0.0,
                cx.theme.palette.selection,
            );
        }
        let pointed_at =
            |block: usize, at: usize| pointed == Some(Pointed::Picture(Spot { block, at }));
        for index in visible.clone() {
            let alpha = stage.deco(index);
            let Some(body) = self.pieces[index].body() else {
                continue;
            };
            let painter = &mut self.showing(painter, origin, index, stage);
            match body {
                Body::Run(run) => {
                    let moving = stage.moving(index);
                    run.paint_text(painter, cx, at(index), alpha, moving.clone(), |byte| {
                        stage.glyph(index, byte)
                    });
                    let origin = run.origin(at(index));
                    for inset in &run.insets {
                        let look = match moving.contains(&inset.at) {
                            true => stage.glyph(index, inset.at),
                            false => Still.glyph(index, inset.at),
                        };
                        let place = (origin.0 + look.offset.0, origin.1 + look.offset.1);
                        let alpha = look.alpha * stage.picture(&inset.link);
                        let lit = pointed_at(index, inset.at);
                        inset.paint(painter, cx.text, &cx.theme.palette, place, alpha, lit);
                    }
                }
                Body::Table(grid) => {
                    grid.paint_text(painter, cx, at(index), alpha);
                    for (start, origin, inset) in grid.placed_insets() {
                        let (x, top) = at(index);
                        let place = (x + origin.0, top + origin.1);
                        let alpha = alpha * stage.picture(&inset.link);
                        let lit = pointed_at(index, start + inset.at);
                        inset.paint(painter, cx.text, &cx.theme.palette, place, alpha, lit);
                    }
                }
                Body::Rule => {}
            }
        }
        for ([from, to], alpha) in stage.underlines() {
            let color = cx.theme.palette.tone(Tone::Syntax(TokenKind::Link));
            let color = color.faded(alpha);
            let line = cx.px(1.0).round().max(1.0) as i32;
            for row in self.rows(from, to, visible.clone(), stage) {
                let row = row.translate(origin.0, origin.1);
                let y = row.bottom() - cx.px(UNDERLINE_RISE).round() as i32;
                painter.fill_rect(Rect::new(row.x, y, row.width, line), color);
            }
        }
    }
}

impl Sheet {
    /// 第 `index` 块这一帧画得到的地方：正从折叠里露出来的，只到下面让开的那块为止。
    fn showing<'p>(
        &self,
        painter: &'p mut Painter,
        origin: (i32, i32),
        index: usize,
        stage: &impl Stage,
    ) -> Painter<'p> {
        let clip = painter.clip();
        let bottom = match stage.until(index) {
            Some(end) => origin.1 + self.painted_top(end, stage),
            None => clip.bottom(),
        };
        painter.clipped(Rect::from_edges(clip.x, clip.y, clip.right(), bottom))
    }

    /// 换下去的 `piece` 旁边画的，照原来的地方（上沿离整篇的上沿 `top`）按 `alpha` 淡。
    pub(crate) fn paint_mark_of(
        &self,
        piece: &Piece,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        area: Rect,
        top: f32,
        alpha: f32,
    ) {
        if let Some(Body::Run(run)) = piece.body() {
            let at = (area.x, area.y + top.round() as i32);
            let size = (area.width, piece.height);
            run.paint_mark(painter, cx, at, size, self.scale, alpha);
        }
    }

    /// 第 `block` 块这一帧画在多高（[`Sheet::top_of`]，再算上正挪着的）。
    fn painted_top(&self, block: usize, stage: &impl Stage) -> i32 {
        self.top_of(block).round() as i32 + stage.drift(block)
    }

    /// 收进折叠的那些块（`gone`，那时标题的上沿在 `title_top`）照原来的样子画：跟着标题（第 `title` 块），只画到第
    /// `end` 块现在的上沿为止，下面的合上来把它们盖掉。
    pub(crate) fn paint_folding(
        &self,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        area: Rect,
        (gone, title_top): (&Sheet, f32),
        (title, end): (usize, usize),
        stage: &impl Stage,
    ) {
        let clip = painter.clip();
        let bottom = area.y + self.painted_top(end, stage);
        let shift = self.painted_top(title, stage) - title_top.round() as i32;
        gone.paint(
            &mut painter.clipped(Rect::from_edges(clip.x, clip.y, clip.right(), bottom)),
            cx,
            area.translate(0, shift),
            |_| Vec::new(),
            |_| Vec::new(),
            &Still,
        );
    }
}

impl Run {
    /// 折叠标题的三角，竖着对着头一行的正中：`turn` 是 0 时朝右、1 时朝下。
    fn paint_triangle(
        &self,
        painter: &mut Painter,
        at: (i32, i32),
        scale: f32,
        turn: f32,
        color: Color,
    ) {
        let caret = self.paragraph.caret(0);
        let size = FOLD_SIZE * scale;
        let center = (
            at.0 as f32 + size / 2.0,
            at.1 as f32 + self.at.1 + caret.top + caret.height / 2.0,
        );
        let (sin, cos) = (turn * std::f32::consts::FRAC_PI_2).sin_cos();
        let points = [(-0.15, -0.3), (0.15, 0.0), (-0.15, 0.3)].map(|(x, y): (f32, f32)| {
            let (x, y) = (x * size, y * size);
            (center.0 + x * cos - y * sin, center.1 + x * sin + y * cos)
        });
        painter.draw_polyline(&points, 1.8 * scale, color);
    }

    /// 每一截字的颜色，按 `alpha` 淡。
    pub(super) fn colors(&self, cx: &PaintCx<'_>, alpha: f32) -> Vec<Color> {
        let palette = &cx.theme.palette;
        let faded = |color: Color| color.with_alpha(color.a * alpha);
        match self.spans.is_empty() {
            true => vec![faded(palette.tone(self.tone))],
            false => self
                .spans
                .iter()
                .map(|span| faded(palette.tone(span.tone.unwrap_or(self.tone))))
                .collect(),
        }
    }

    fn origin(&self, at: (i32, i32)) -> (i32, i32) {
        (
            at.0 + self.at.0.round() as i32,
            at.1 + self.at.1.round() as i32,
        )
    }

    /// 旁边画的：列表的点、引用的竖条、代码块的底，按 `alpha` 淡；`scale` 是整篇排的时候的缩放。
    fn paint_mark(
        &self,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        at: (i32, i32),
        (width, height): (i32, f32),
        scale: f32,
        alpha: f32,
    ) {
        let palette = &cx.theme.palette;
        let faded = |color: Color| color.with_alpha(color.a * alpha);
        let line_height = self.paragraph.line_height();
        match &self.deco {
            // 三角会转、会亮，另外画（[`Self::paint_triangle`]）。
            Deco::Plain | Deco::Fold { .. } => {}
            Deco::Marker { label, x } => {
                let y = at.1 + self.at.1.round() as i32;
                label.draw(
                    painter,
                    cx.text,
                    at.0 + x.round() as i32,
                    y,
                    faded(palette.muted),
                );
            }
            Deco::Check { x, done } => {
                let size = (CHECK_SIZE * scale).round();
                let rect = Rect::new(
                    at.0 + x.round() as i32,
                    at.1 + (self.at.1 + (line_height - size) / 2.0).round() as i32,
                    size as i32,
                    size as i32,
                );
                let radius = cx.px(cx.theme.radius.of(Corner::Checkbox)).min(size / 2.0);
                match done {
                    true => {
                        painter.fill_rounded_rect(rect, radius, faded(palette.accent));
                        check_mark(painter, rect, faded(palette.on_accent), cx.px(1.6));
                    }
                    false => painter.stroke_rounded_rect(
                        rect,
                        radius,
                        cx.px(1.5),
                        faded(palette.outline),
                    ),
                }
            }
            Deco::Quote { x } => {
                let bar = (QUOTE_BAR * scale).round().max(1.0);
                let rect = Rect::new(
                    at.0 + x.round() as i32,
                    at.1 + self.at.1.round() as i32,
                    bar as i32,
                    self.paragraph.height().ceil() as i32,
                );
                painter.fill_rounded_rect(rect, bar / 2.0, faded(palette.outline));
            }
            Deco::Panel { label } => {
                let panel = Rect::new(at.0, at.1, width, height.round() as i32);
                let radius = cx.px(cx.theme.radius.of(Corner::Panel));
                painter.fill_rounded_rect(panel, radius, faded(palette.raised));
                if let Some(label) = label {
                    let pad = (CODE_PADDING * scale).round() as i32;
                    label.draw(
                        painter,
                        cx.text,
                        at.0 + pad,
                        at.1 + pad,
                        faded(palette.faint),
                    );
                }
            }
        }
    }

    /// 行内代码的底，按 `alpha` 淡。
    fn paint_backgrounds(
        &self,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        at: (i32, i32),
        alpha: f32,
    ) {
        let origin = self.origin(at);
        paint_backgrounds(painter, cx, &self.spans, alpha, |range| {
            self.paragraph
                .spans(range)
                .into_iter()
                .map(|rect| rect.translate(origin.0, origin.1))
                .collect()
        });
    }

    /// 画字：`moving` 里那几个字节开头的字按 `look` 挪、淡；删除线按 `alpha` 淡。
    fn paint_text(
        &self,
        painter: &mut Painter,
        cx: &mut PaintCx<'_>,
        at: (i32, i32),
        alpha: f32,
        moving: Range<usize>,
        look: impl FnMut(usize) -> GlyphLook,
    ) {
        let origin = self.origin(at);
        let colors = self.colors(cx, 1.0);
        match moving.is_empty() {
            true => self.paragraph.draw_spans(painter, cx.text, origin, &colors),
            false => self
                .paragraph
                .draw_with(painter, cx.text, origin, &colors, moving, look),
        }
        paint_strikes(painter, cx, &self.spans, &self.colors(cx, alpha), |range| {
            self.paragraph
                .spans(range)
                .into_iter()
                .map(|rect| rect.translate(origin.0, origin.1))
                .collect()
        });
    }
}

/// 待办框里的勾：两笔折线。
fn check_mark(painter: &mut Painter, rect: Rect, color: Color, stroke: f32) {
    let (x, y, size) = (rect.x as f32, rect.y as f32, rect.width as f32);
    let points = [
        (x + size * 0.27, y + size * 0.52),
        (x + size * 0.44, y + size * 0.68),
        (x + size * 0.74, y + size * 0.34),
    ];
    painter.draw_polyline(&points, stroke, color);
}
