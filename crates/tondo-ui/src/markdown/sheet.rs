//! 一篇 Markdown 排好的样子：一块块从上往下排（[`Piece`]：一段字和它的几何——列表的符号、待办框、引用的竖条、代码
//! 块的底——或者一个表格），会按位置找字、按字找位置、给出选中的那几块、画。只读的 [`super::markdown`] 整篇都是渲染
//! 好的块；编辑器里光标所在那块换成照原文排的，块和块之间还有单独显示的行，改了哪几块只换哪几块（[`Sheet::splice`]）。
//!
//! 只排露出来的那些（见 `sheet_sight.rs`）：长文章也只花一屏的工夫、一屏的内存。
//!
//! 位置用 [`Spot`]：第几块、这一块排出来的字里第几个字节。表格这一块的字是各格连起来的（见 [`Grid`]）。

use std::borrow::Cow;
use std::ops::Range;

use tondo::{FontStyle, FontWeight, GlyphPlace, Glyphs, Paragraph, Rect, TextLine, TextSystem};

use super::document::{Block, Document, ListMarker, TextKind};
use super::grid::Grid;
use super::styles::{code_styles, heading_size, inline_styles, LiveLook, SourceLook};
use crate::theme::{TextSize, TextSizes, Tone};
use crate::widget::LayoutCx;
use crate::widgets::text::{span_ranges, SpanStyle};

/// 块和块之间隔多远（逻辑像素）。
const BLOCK_GAP: f32 = 10.0;
/// 标题上面再多空出的（不是第一块时）：一节的开头一眼看得出。
const HEADING_SPACE: f32 = 8.0;
/// 列表每深一层、引用每多套一层往里缩多少。
const INDENT: f32 = 20.0;
/// 待办项的勾选框多大，和后面的字隔多远。
const CHECK_SIZE: f32 = 14.0;
const CHECK_GAP: f32 = 6.0;
/// 引用左边那道竖条多宽，和字隔多远。
const QUOTE_BAR: f32 = 3.0;
const QUOTE_GAP: f32 = 12.0;
/// 代码块的字离底的边多远，标注的语言和代码隔多远。
const CODE_PADDING: f32 = 12.0;
const CODE_LABEL_GAP: f32 = 4.0;

/// 排好的一篇里的一个位置：第几块、这一块排出来的字里第几个字节。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Spot {
    pub(crate) block: usize,
    pub(crate) at: usize,
}

/// 按什么排：宽（物理像素）、缩放、字号的单位（一逻辑像素的字号排成几个物理像素）、各档字号。哪样变了整篇重排。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Form {
    pub(crate) width: f32,
    scale: f32,
    unit: f32,
    sizes: TextSizes,
}

impl Form {
    pub(crate) fn of<S>(cx: &LayoutCx<'_, S>, width: f32) -> Self {
        Self {
            width,
            scale: cx.scale(),
            unit: cx.font_px(1.0),
            sizes: cx.theme().text,
        }
    }

    /// 除了宽，都放大到 `zoom` 倍。
    pub(crate) fn zoomed(self, zoom: f32) -> Self {
        Self {
            scale: self.scale * zoom,
            unit: self.unit * zoom,
            ..self
        }
    }

    pub(crate) fn scale(&self) -> f32 {
        self.scale
    }
}

/// 排字用的：字体系统和排法。排版时从 [`LayoutCx`] 来；编辑器打了字当场重排改了的那几块，用上次排版的排法。
pub(crate) struct Shaper<'a> {
    pub(super) text: &'a mut TextSystem,
    form: Form,
}

impl<'a> Shaper<'a> {
    pub(crate) fn new(text: &'a mut TextSystem, form: Form) -> Self {
        Self { text, form }
    }

    pub(super) fn px(&self, logical: f32) -> f32 {
        logical * self.form.scale
    }

    pub(super) fn font_px(&self, size: TextSize) -> f32 {
        self.form.sizes.of(size) * self.form.unit
    }
}

pub(crate) struct Sheet {
    pieces: Vec<Piece>,
    /// 块和块之间隔多远（物理像素）。
    gap: f32,
    /// 按多大的缩放排的：勾、竖条、代码块的边画的时候照它。
    scale: f32,
    width: f32,
    height: f32,
    sight: Sight,
}

/// 一块：上沿（由 [`Sheet`] 一块接一块排）、多高（物理像素，相对整篇的左上角）、不是第一块时上面多空出的、里面是
/// 什么。还没排、离得远又丢掉了的里面是空的，高是估的、上次量的（见 `sheet_sight.rs`）。
pub(crate) struct Piece {
    top: f32,
    height: f32,
    space: f32,
    body: Option<Box<Body>>,
}

enum Body {
    /// 一段字（段落、标题、列表项、引用、代码块，照原文排的一块、一行）。
    Run(Run),
    Table(Grid),
    Rule,
}

/// 一段字和它旁边的东西。
struct Run {
    /// 段落离块左上角多远。
    at: (f32, f32),
    paragraph: Paragraph,
    spans: Vec<SpanStyle>,
    tone: Tone,
    deco: Deco,
}

/// 字旁边画的。
enum Deco {
    Plain,
    /// 列表项的圆点、序号（离块左边多远）。
    Marker {
        label: TextLine,
        x: f32,
    },
    /// 待办项的方框（离块左边多远、勾没勾）。
    Check {
        x: f32,
        done: bool,
    },
    /// 引用左边的竖条（离块左边多远）。
    Quote {
        x: f32,
    },
    /// 代码块：整块垫底，上面一行标注的语言（照原文排时语言在第一行里，不另标）。
    Panel {
        label: Option<TextLine>,
    },
}

impl Deco {
    fn x(&self) -> f32 {
        match self {
            Deco::Marker { x, .. } | Deco::Check { x, .. } | Deco::Quote { x } => *x,
            Deco::Plain | Deco::Panel { .. } => 0.0,
        }
    }
}

impl Sheet {
    pub(crate) fn new(form: Form) -> Self {
        Self {
            pieces: Vec::new(),
            gap: (BLOCK_GAP * form.scale).round(),
            scale: form.scale,
            width: form.width,
            height: 0.0,
            sight: Sight::default(),
        }
    }

    /// 把第 `range` 那几块拿出来，后面的先不挪（编辑器对着新的分段一块块留下、换掉，再 [`Self::put`] 回来）。
    pub(crate) fn take(&mut self, range: Range<usize>) -> Vec<Piece> {
        self.pieces.drain(range).collect()
    }

    /// 在第 `at` 块那里放回 `pieces`，从它起重新定上沿。
    pub(crate) fn put(&mut self, at: usize, pieces: Vec<Piece>) {
        self.pieces.splice(at..at, pieces);
        self.stack(at);
    }

    /// 从第 `from` 块起一块接一块定上沿。
    fn stack(&mut self, from: usize) {
        let mut top = match from.checked_sub(1) {
            Some(before) => {
                let before = &self.pieces[before];
                (before.top + before.height + self.gap).round()
            }
            None => 0.0,
        };
        for (index, piece) in self.pieces.iter_mut().enumerate().skip(from) {
            if index > 0 {
                top += piece.space;
            }
            piece.top = top;
            top = (top + piece.height + self.gap).round();
        }
        self.height = self
            .pieces
            .last()
            .map_or(0.0, |last| last.top + last.height);
    }

    pub(crate) fn height(&self) -> f32 {
        self.height
    }

    pub(crate) fn piece(&self, block: usize) -> &Piece {
        &self.pieces[block]
    }

    /// 第 `unit` 个单元（`document` 是排这篇的那份）文字里 `range` 这一段在排好的里面从哪到哪。
    pub(crate) fn unit_span(
        &self,
        document: &Document,
        unit: usize,
        range: Range<usize>,
    ) -> Option<(Spot, Spot)> {
        let block = document.block_of_unit(unit)?;
        let start = match (&document.blocks()[block], self.pieces[block].body()) {
            (Block::Table { header, .. }, Some(Body::Table(grid))) => {
                let cell = unit - header.first()?.unit;
                grid.at_of(cell / header.len(), cell % header.len(), 0)
            }
            _ => 0,
        };
        let spot = |at| Spot {
            block,
            at: start + at,
        };
        Some((spot(range.start), spot(range.end)))
    }

    /// 离 `(x, y)`（物理像素，相对整篇的左上角）最近的位置：块和块之间的空白算离得近的那一块。那一块要排好了的
    /// （露着的、[`Self::unfold_around`] 过的都是），没排的只说得出是它的开头。
    pub(crate) fn hit(&self, x: f32, y: f32) -> Spot {
        let Some(block) = self.nearest(y) else {
            return Spot::default();
        };
        let piece = &self.pieces[block];
        let y = y - piece.top;
        let at = match piece.body() {
            Some(Body::Run(run)) => {
                let inside = (y - run.at.1).clamp(0.0, (run.paragraph.height() - 1.0).max(0.0));
                run.paragraph.hit(x - run.at.0, inside)
            }
            Some(Body::Table(grid)) => grid.hit(x, y),
            Some(Body::Rule) | None => 0,
        };
        Spot { block, at }
    }

    fn nearest(&self, y: f32) -> Option<usize> {
        let after = self.pieces.partition_point(|piece| piece.top <= y);
        let below = self.pieces.get(after);
        let above = after
            .checked_sub(1)
            .map(|index| (index, &self.pieces[index]));
        match (above, below) {
            (Some((index, piece)), _) if y < piece.top + piece.height => Some(index),
            (Some((index, piece)), Some(next)) => {
                let closer_above = y - (piece.top + piece.height) <= next.top - y;
                Some(if closer_above { index } else { after })
            }
            (Some((index, _)), None) => Some(index),
            (None, Some(_)) => Some(0),
            (None, None) => None,
        }
    }

    /// 光标放在 `spot` 时那一道竖线（物理像素，相对整篇的左上角：左、上、高）。
    pub(crate) fn caret(&self, spot: Spot) -> (f32, f32, f32) {
        let Some(piece) = self.pieces.get(spot.block) else {
            return (0.0, 0.0, 0.0);
        };
        match piece.body() {
            Some(Body::Run(run)) => {
                let caret = run.paragraph.caret(spot.at);
                (
                    run.at.0 + caret.x,
                    piece.top + run.at.1 + caret.top,
                    caret.height,
                )
            }
            Some(Body::Table(grid)) => {
                let (x, top, height) = grid.caret(spot.at);
                (x, piece.top + top, height)
            }
            Some(Body::Rule) | None => (0.0, piece.top, piece.height),
        }
    }

    /// `spot` 所在那一排的开头（`end` 是假）或结尾（Home、End）。
    pub(crate) fn row_edge(&self, spot: Spot, end: bool) -> Spot {
        let (_, top, height) = self.caret(spot);
        let x = if end { f32::MAX } else { f32::MIN };
        let at = self.hit(x, top + height / 2.0);
        match at.block == spot.block {
            true => at,
            false => spot,
        }
    }

    /// 从 `spot` 往上（`down` 是往下）挪一排，尽量停在横坐标 `column`：到了这一块的头（尾）就挪到上一块的最后一排
    /// （下一块的第一排）；已经在整篇最上（最下）一排是 `None`。
    pub(crate) fn vertical(&self, spot: Spot, down: bool, column: f32) -> Option<Spot> {
        let (_, top, height) = self.caret(spot);
        let (inner_top, inner_bottom) = self.pieces.get(spot.block)?.content();
        let y = match down {
            true if top + height + 0.5 < inner_bottom => top + height + 0.5,
            true => self.pieces.get(spot.block + 1)?.content().0 + 0.5,
            false if top - 0.5 >= inner_top => top - 0.5,
            false => self.pieces.get(spot.block.checked_sub(1)?)?.content().1 - 0.5,
        };
        Some(self.hit(column, y))
    }

    /// 表格那一块里 `spot` 在第几行、第几列、格里第几个字节（表头是第 0 行）；不是表格是 `None`。
    pub(crate) fn table_cell(&self, spot: Spot) -> Option<(usize, usize, usize)> {
        match self.pieces.get(spot.block)?.body()? {
            Body::Table(grid) => Some(grid.cell_of(spot.at)),
            _ => None,
        }
    }

    /// 表格那一块（第 `block` 块）第 `row` 行第 `column` 列的格里第 `at` 个字节。
    pub(crate) fn table_spot(
        &self,
        block: usize,
        (row, column, at): (usize, usize, usize),
    ) -> Spot {
        let at = match self.pieces[block].body() {
            Some(Body::Table(grid)) => grid.at_of(row, column, at),
            _ => at,
        };
        Spot { block, at }
    }

    /// `from..to` 选中的那些字在每一排上占的地方（物理像素，相对整篇的左上角）：每块一排排地给，按从上到下，过渡时跟着
    /// 块挪（`stage`）。只给 `shown` 那几块里的：选了整篇也只算看得见的。
    pub(crate) fn rows(
        &self,
        from: Spot,
        to: Spot,
        shown: Range<usize>,
        stage: &impl Stage,
    ) -> Vec<Rect> {
        let mut rows = Vec::new();
        if from >= to {
            return rows;
        }
        for block in from.block.max(shown.start)..(to.block + 1).min(shown.end) {
            let piece = &self.pieces[block];
            let start = if block == from.block { from.at } else { 0 };
            let end = if block == to.block {
                to.at
            } else {
                piece.len()
            };
            let top = piece.top.round() as i32 + stage.drift(block);
            let Some(body) = piece.body() else {
                continue;
            };
            match body {
                Body::Run(run) => {
                    let at = (run.at.0.round() as i32, top + run.at.1.round() as i32);
                    rows.extend(
                        run.paragraph
                            .spans(start..end)
                            .into_iter()
                            .map(|rect| rect.translate(at.0, at.1)),
                    );
                }
                Body::Table(grid) => rows.extend(grid.rows_of(start..end, top)),
                // 分隔线整条选上（选中从它上面跨到下面时）。
                Body::Rule if block != from.block && block != to.block => rows.push(Rect::new(
                    0,
                    top,
                    self.width_of(block),
                    piece.height.round() as i32,
                )),
                Body::Rule => {}
            }
        }
        rows
    }

    fn width_of(&self, block: usize) -> i32 {
        match self.pieces[block].body() {
            Some(Body::Run(run)) => (run.at.0 + run.paragraph.width()).ceil() as i32,
            Some(Body::Table(grid)) => grid.width().ceil() as i32,
            Some(Body::Rule) | None => self.width.ceil() as i32,
        }
    }

    /// `spot` 所在的词（双击选词）。
    pub(crate) fn word_at(&self, spot: Spot) -> Range<usize> {
        match self.pieces[spot.block].body() {
            Some(Body::Run(run)) => run.paragraph.word_at(spot.at),
            Some(Body::Table(grid)) => grid.word_at(spot.at),
            Some(Body::Rule) | None => 0..0,
        }
    }

    /// `spot` 所在的那一块（三击选一整块：一段、一个代码块、表格的一格）。
    pub(crate) fn line_at(&self, spot: Spot) -> Range<usize> {
        let piece = &self.pieces[spot.block];
        match piece.body() {
            Some(Body::Table(grid)) => grid.cell_range(spot.at),
            _ => 0..piece.len(),
        }
    }

    /// 读屏软件念的：每块一个节点（标题、段落、代码、表格），位置相对整篇的左上角。`blocks` 按先后给每一块是文章里
    /// 的哪一块（`None` 是编辑器里块和块之间单独显示的一行）和它的字。
    pub(crate) fn parts<'a>(
        &self,
        blocks: impl IntoIterator<Item = (Option<&'a Block>, Cow<'a, str>)>,
    ) -> Vec<(tondo::accesskit::Role, String, Rect, Option<usize>)> {
        use tondo::accesskit::Role;
        self.pieces
            .iter()
            .zip(blocks)
            .enumerate()
            .map(|(index, (piece, (block, text)))| {
                let (role, level) = match block {
                    Some(Block::Text {
                        kind: TextKind::Heading(level),
                        ..
                    }) => (Role::Heading, Some(usize::from(*level))),
                    Some(Block::Text { .. }) | None => (Role::Paragraph, None),
                    Some(Block::Code { .. }) => (Role::Code, None),
                    Some(Block::Table { .. }) => (Role::Table, None),
                    Some(Block::Rule) => (Role::Splitter, None),
                };
                let rect = Rect::new(
                    0,
                    piece.top.round() as i32,
                    self.width_of(index).max(1),
                    piece.height.round() as i32,
                );
                (role, text.into_owned(), rect, level)
            })
            .collect()
    }
}

impl Piece {
    /// 上沿（相对整篇的上沿）。
    pub(crate) fn top(&self) -> f32 {
        self.top
    }

    pub(crate) fn height(&self) -> f32 {
        self.height
    }

    fn new(height: f32, space: f32, body: Body) -> Self {
        Self {
            top: 0.0,
            height,
            space,
            body: Some(Box::new(body)),
        }
    }

    fn body(&self) -> Option<&Body> {
        self.body.as_deref()
    }

    pub(crate) fn is_laid(&self) -> bool {
        self.body.is_some()
    }

    /// 排好的一段字（不是表格、分隔线）。
    pub(crate) fn text(&self) -> Option<&str> {
        match self.body()? {
            Body::Run(run) => Some(run.paragraph.text()),
            Body::Table(_) | Body::Rule => None,
        }
    }

    /// 排出来的字有多少字节（没排的是 0）。
    pub(crate) fn len(&self) -> usize {
        match self.body() {
            Some(Body::Run(run)) => run.paragraph.text().len(),
            Some(Body::Table(grid)) => grid.len(),
            Some(Body::Rule) | None => 0,
        }
    }

    /// 段落的左上角（相对这一块的左上角）和每个字占的地方（相对段落）；表格、分隔线不一个字一个字地动，没有。
    pub(crate) fn glyphs(&self) -> Option<((f32, f32), Vec<GlyphPlace>)> {
        match self.body()? {
            Body::Run(run) => Some((run.at, run.paragraph.places())),
            Body::Table(_) | Body::Rule => None,
        }
    }

    /// 旁边画的和 `other` 旁边的是同一种，离块左边一样远（都没画也算）。
    pub(crate) fn marked_like(&self, other: &Piece) -> bool {
        let deco = |piece: &Piece| match piece.body() {
            Some(Body::Run(run)) => Some((std::mem::discriminant(&run.deco), run.deco.x())),
            Some(Body::Table(_) | Body::Rule) | None => None,
        };
        deco(self) == deco(other)
    }

    /// 旁边画了东西（列表的点、引用的竖条、代码块的底）。
    pub(crate) fn is_marked(&self) -> bool {
        let Some(Body::Run(run)) = self.body() else {
            return false;
        };
        !matches!(run.deco, Deco::Plain)
    }

    /// `keep` 的那些字节开头的字照现在排的样子另存一份，和每一截的颜色（换下去的字照原样淡出）。
    pub(crate) fn keep(&self, keep: impl Fn(usize) -> bool) -> Option<(Glyphs, Vec<Tone>)> {
        let Some(Body::Run(run)) = self.body() else {
            return None;
        };
        let tones = match run.spans.is_empty() {
            true => vec![run.tone],
            false => run
                .spans
                .iter()
                .map(|span| span.tone.unwrap_or(run.tone))
                .collect(),
        };
        Some((run.paragraph.glyphs(keep), tones))
    }

    /// 字占的那一截的上沿、下沿（相对整篇的上沿；代码块不算垫底多出的边）。
    fn content(&self) -> (f32, f32) {
        match self.body() {
            Some(Body::Run(run)) => {
                let top = self.top + run.at.1;
                (top, top + run.paragraph.height())
            }
            Some(Body::Table(_) | Body::Rule) | None => (self.top, self.top + self.height),
        }
    }

    /// 渲染好的一块。
    pub(crate) fn rendered(shaper: &mut Shaper<'_>, block: &Block) -> Self {
        let width = shaper.form.width;
        let px = shaper.form.scale;
        let (height, body) = match block {
            Block::Text {
                kind,
                marker,
                content,
            } => {
                let inline = &content.inline;
                let spans = inline_styles(inline, text_weight(*kind));
                let marker = marker.map(Mark::Drawn);
                let run = lay_text(shaper, *kind, marker, &inline.text, spans);
                (run.paragraph.height().ceil(), Body::Run(run))
            }
            Block::Code {
                language,
                content,
                lines,
            } => {
                let pad = (CODE_PADDING * px).round();
                let label = language.as_deref().map(|language| {
                    let size = shaper.font_px(TextSize::Caption);
                    let style = FontStyle {
                        monospace: true,
                        ..FontStyle::default()
                    };
                    shaper.text.rich_line(&[(language, style)], size)
                });
                let below = label.as_ref().map_or(0.0, |label| {
                    label.height().ceil() + (CODE_LABEL_GAP * px).round()
                });
                let text = &content.inline.text;
                let spans = code_styles(text, lines);
                let paragraph = shape(
                    shaper,
                    text,
                    &spans,
                    TextSize::Caption,
                    None,
                    width - 2.0 * pad,
                );
                let height = pad + below + paragraph.height().ceil() + pad;
                let run = Run {
                    at: (pad, pad + below),
                    paragraph,
                    spans,
                    tone: Tone::Text,
                    deco: Deco::Panel { label },
                };
                (height, Body::Run(run))
            }
            Block::Table {
                alignments,
                header,
                rows,
            } => {
                let grid = Grid::lay(shaper, alignments, header, rows, width);
                (grid.height(), Body::Table(grid))
            }
            Block::Rule => (px.round().max(1.0), Body::Rule),
        };
        Self::new(height, space_above(&shaper.form, block), body)
    }

    /// 编辑器里的一段字（段落、标题、列表项、引用）照原文排、藏了符号的样子（`look`）：缩进、列表的点、引用的竖条
    /// 和渲染好的一样；列表的符号露出来时不画点，字还在原来的地方。
    pub(crate) fn live(shaper: &mut Shaper<'_>, block: &Block, look: &LiveLook) -> Self {
        let Block::Text { kind, marker, .. } = block else {
            return Self::rendered(shaper, block);
        };
        let marker = match look.raw_marker {
            Some(end) => Some(Mark::Written(&look.text[..end])),
            None => marker.map(Mark::Drawn),
        };
        let run = lay_text(shaper, *kind, marker, &look.text, look.styles.clone());
        Self::new(
            run.paragraph.height().ceil(),
            space_above(&shaper.form, block),
            Body::Run(run),
        )
    }

    /// 照原文排的一块（光标在里面的代码块、表格、分隔线），或块和块之间单独显示的一行。
    pub(crate) fn source(shaper: &mut Shaper<'_>, look: &SourceLook) -> Self {
        let width = shaper.form.width;
        let px = shaper.form.scale;
        let pad = match look.panel {
            true => (CODE_PADDING * px).round(),
            false => 0.0,
        };
        let paragraph = shape(
            shaper,
            &look.text,
            &look.styles,
            look.size,
            look.weight,
            width - 2.0 * pad,
        );
        let height = pad + paragraph.height().ceil() + pad;
        let run = Run {
            at: (pad, pad),
            paragraph,
            spans: look.styles.clone(),
            tone: Tone::Text,
            deco: match look.panel {
                true => Deco::Panel { label: None },
                false => Deco::Plain,
            },
        };
        Self::new(height, 0.0, Body::Run(run))
    }
}

/// 这一块不是第一块时上面多空出多少：标题前面多一截。
fn space_above(form: &Form, block: &Block) -> f32 {
    match block {
        Block::Text {
            kind: TextKind::Heading(_),
            ..
        } => (HEADING_SPACE * form.scale).round(),
        _ => 0.0,
    }
}

/// 一段字的粗细：标题整段半粗。
fn text_weight(kind: TextKind) -> Option<FontWeight> {
    match kind {
        TextKind::Heading(_) => Some(FontWeight::Semibold),
        _ => None,
    }
}

/// 列表项前面的符号：画出来的，或者编辑器里露着的原文（连着前面的缩进，在这一段字的开头）。
enum Mark<'a> {
    Drawn(ListMarker),
    Written(&'a str),
}

/// 列表项的字离它的符号多远：接在符号和一个空格后面，和打出来的一样宽。
fn behind_marker(shaper: &mut Shaper<'_>, marker: ListMarker) -> f32 {
    match marker {
        ListMarker::Bullet => body_line(shaper, "- ").width(),
        ListMarker::Ordered(number) => body_line(shaper, &format!("{number}. ")).width(),
        ListMarker::Task { .. } => (CHECK_SIZE + CHECK_GAP) * shaper.form.scale,
    }
}

/// 排一段分截的字 `text`：缩进、列表的符号（`mark`；没给的不画）、引用的竖条照这一段是什么。
fn lay_text(
    shaper: &mut Shaper<'_>,
    kind: TextKind,
    mark: Option<Mark<'_>>,
    text: &str,
    spans: Vec<SpanStyle>,
) -> Run {
    let px = shaper.form.scale;
    let width = shaper.form.width;
    let weight = text_weight(kind);
    let (size, tone) = match kind {
        TextKind::Heading(level) => (heading_size(level), Tone::Text),
        TextKind::Quote { .. } => (TextSize::Body, Tone::Muted),
        _ => (TextSize::Body, Tone::Text),
    };
    let (left, deco) = match kind {
        TextKind::ListItem { depth, behind } => {
            let x = (depth as f32 * INDENT * px).round();
            let words = x + behind_marker(shaper, behind).round();
            match mark {
                Some(Mark::Written(raw)) => {
                    // 原文伸到字的左边去，字不挪；最后的空格可能还没打，照打了算。缩进比画出来的还宽时从头排。
                    let raw = body_line(shaper, &format!("{} ", raw.trim_end()));
                    ((words - raw.width()).round().max(0.0), Deco::Plain)
                }
                Some(Mark::Drawn(ListMarker::Task { done })) => (words, Deco::Check { x, done }),
                Some(Mark::Drawn(ListMarker::Bullet)) => {
                    let label = body_line(shaper, "•");
                    (words, Deco::Marker { label, x })
                }
                Some(Mark::Drawn(ListMarker::Ordered(number))) => {
                    let label = body_line(shaper, &format!("{number}."));
                    (words, Deco::Marker { label, x })
                }
                None => (words, Deco::Plain),
            }
        }
        TextKind::Quote { depth } => {
            // 套了几层的，外面几层的竖条不重复画，只往里缩。
            let x = (depth.saturating_sub(1) as f32 * INDENT * px).round();
            (
                x + ((QUOTE_BAR + QUOTE_GAP) * px).round(),
                Deco::Quote { x },
            )
        }
        _ => (0.0, Deco::Plain),
    };
    let paragraph = shape(shaper, text, &spans, size, weight, width - left);
    Run {
        at: (left, 0.0),
        paragraph,
        spans,
        tone,
        deco,
    }
}

fn body_line(shaper: &mut Shaper<'_>, label: &str) -> TextLine {
    let size = shaper.font_px(TextSize::Body);
    shaper.text.line(label, size, FontWeight::Regular)
}

/// 按宽 `width` 排一段分截的字。没分截（空的）照整段的粗细排。
pub(super) fn shape(
    shaper: &mut Shaper<'_>,
    text: &str,
    spans: &[SpanStyle],
    size: TextSize,
    weight: Option<FontWeight>,
    width: f32,
) -> Paragraph {
    let size_px = shaper.font_px(size);
    let weight = weight.unwrap_or(size.weight());
    let parts: Vec<(&str, FontStyle)> = span_ranges(spans)
        .map(|(range, span)| (&text[range], span.font(weight)))
        .collect();
    match parts.is_empty() {
        true => shaper
            .text
            .paragraph("", size_px, weight, Some(width.max(1.0))),
        false => shaper
            .text
            .rich_paragraph(&parts, size_px, Some(width.max(1.0))),
    }
}

#[path = "sheet_paint.rs"]
mod paint;
#[path = "sheet_sight.rs"]
mod sight;

pub(crate) use paint::{Stage, Still};
use sight::Sight;
