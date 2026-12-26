//! 把一块排成 [`Piece`]：渲染好的（[`Piece::rendered`]）、编辑器里藏了符号的（[`Piece::live`]）、照原文的
//! （[`Piece::source`]）。一段字的缩进、列表的点、引用的竖条都在 [`lay_text`] 里算。

use tondo::{FontStyle, FontWeight, Paragraph, TextLine};

use super::super::document::{Block, InlinePicture, ListMarker, TextKind};
use super::super::grid::Grid;
use super::super::insets::{make_room, settle};
use super::super::styles::{
    code_styles, heading_size, inline_styles, space_keys, LiveLook, SourceLook,
};
use super::{
    Body, Deco, Form, Piece, Run, Shaper, CHECK_GAP, CHECK_SIZE, CODE_LABEL_GAP, CODE_PADDING,
    FOLD_ROOM, HEADING_SPACE, INDENT, QUOTE_BAR, QUOTE_GAP,
};
use crate::theme::{TextSize, Tone};
use crate::units::Align;
use crate::widgets::text::{span_ranges, SpanStyle};

impl Piece {
    /// 渲染好的一块。
    pub(crate) fn rendered(shaper: &mut Shaper<'_>, block: &Block) -> Self {
        let width = shaper.form.width;
        let px = shaper.form.scale;
        let (height, body) = match block {
            Block::Text {
                kind,
                marker,
                align,
                content,
            } => {
                let inline = &content.inline;
                let spans = inline_styles(inline, text_weight(*kind));
                let pictures = inline.pictures.iter().map(|picture| (picture.at, picture));
                let run = lay_text(
                    shaper,
                    (*kind, marker.map(Mark::Drawn), *align),
                    &inline.text,
                    spans,
                    pictures,
                );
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
                    insets: Vec::new(),
                    tone: Tone::Text,
                    deco: Deco::Panel { label },
                };
                (height, Body::Run(run))
            }
            Block::Table {
                align,
                alignments,
                header,
                rows,
            } => {
                let grid = Grid::lay(shaper, (*align, alignments), header, rows, width);
                (grid.height(), Body::Table(grid))
            }
            Block::Rule => (px.round().max(1.0), Body::Rule),
        };
        Self::new(height, space_above(&shaper.form, block), body)
    }

    /// 编辑器里的一段字（段落、标题、列表项、引用）照原文排、藏了符号的样子（`look`）：缩进、列表的点、引用的竖条
    /// 和渲染好的一样；列表的符号露出来时不画点，字还在原来的地方。
    pub(crate) fn live(shaper: &mut Shaper<'_>, block: &Block, look: &LiveLook) -> Self {
        let Block::Text {
            kind,
            marker,
            align,
            content,
        } = block
        else {
            return Self::rendered(shaper, block);
        };
        let marker = match look.raw_marker {
            Some(end) => Some(Mark::Written(&look.text[..end])),
            None => marker.map(Mark::Drawn),
        };
        let pictures =
            (look.pictures.iter()).map(|(at, picture)| (*at, &content.inline.pictures[*picture]));
        let run = lay_text(
            shaper,
            (*kind, marker, *align),
            &look.text,
            look.styles.clone(),
            pictures,
        );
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
            insets: Vec::new(),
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
pub(super) fn space_above(form: &Form, block: &Block) -> f32 {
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

/// 一段字前面的符号：画出来的，或者编辑器里露着的原文（连着前面的缩进，在这一段字的开头）。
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
        ListMarker::Fold { .. } => unreachable!("折叠的标题不是列表项"),
    }
}

/// 排一段分截的字 `text`，`pictures` 是里面的图（第几个字节、是哪张）：缩进、前面的符号（没给的不画）、引用的竖条照这一段
/// 是什么。
fn lay_text<'a>(
    shaper: &mut Shaper<'_>,
    (kind, mark, align): (TextKind, Option<Mark<'_>>, Align),
    text: &str,
    mut spans: Vec<SpanStyle>,
    pictures: impl IntoIterator<Item = (usize, &'a InlinePicture)>,
) -> Run {
    let px = shaper.form.scale;
    let width = shaper.form.width;
    let weight = text_weight(kind);
    let (size, tone) = match kind {
        TextKind::Heading(level) => (heading_size(level), Tone::Text),
        TextKind::Quote { .. } => (TextSize::Body, Tone::Muted),
        _ => (TextSize::Body, Tone::Text),
    };
    let (left, deco) = match (kind, mark) {
        (TextKind::ListItem { depth, behind }, mark) => {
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
                Some(Mark::Drawn(ListMarker::Fold { .. })) | None => (words, Deco::Plain),
            }
        }
        (TextKind::Quote { depth }, _) => {
            // 套了几层的，外面几层的竖条不重复画，只往里缩。
            let x = (depth.saturating_sub(1) as f32 * INDENT * px).round();
            (
                x + ((QUOTE_BAR + QUOTE_GAP) * px).round(),
                Deco::Quote { x },
            )
        }
        (
            TextKind::Paragraph | TextKind::Heading(_),
            Some(Mark::Drawn(ListMarker::Fold { open })),
        ) => ((FOLD_ROOM * px).round(), Deco::Fold { open }),
        (TextKind::Paragraph | TextKind::Heading(_), _) => (0.0, Deco::Plain),
    };
    space_keys(&mut spans);
    let mut insets = make_room(shaper, &mut spans, pictures, width - left);
    let mut paragraph = shape(shaper, text, &spans, size, weight, width - left);
    match align {
        Align::Start => {}
        Align::Center => paragraph.center_lines(shaper.text, width - left),
        Align::End => paragraph.right_lines(shaper.text, width - left),
    }
    settle(&mut insets, &paragraph);
    Run {
        at: (left, 0.0),
        paragraph,
        spans,
        insets,
        tone,
        deco,
    }
}

fn body_line(shaper: &mut Shaper<'_>, label: &str) -> TextLine {
    let size = shaper.font_px(TextSize::Body);
    shaper.text.line(label, size, FontWeight::Regular)
}

/// 按宽 `width` 排一段分截的字。没分截（空的）照整段的粗细排。
pub(in crate::markdown) fn shape(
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
