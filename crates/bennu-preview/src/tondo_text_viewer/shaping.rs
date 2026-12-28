//! 把看得见的行排好：行号、着色、搜索命中的底色。

use tondo::{Color, FontStyle, FontWeight, Paragraph, Rect};
use tondo_ui::highlight::{TextToken, TokenKind};
use tondo_ui::{Extent, LayoutCx};

use crate::panel_text::wide_script_runs;
use crate::text_document::{TextPreviewDocument, TextViewerEvent};
use crate::text_preview_viewer::columns_in_row;
use crate::text_view::TextViewSettings;
use crate::tondo_panel::PreviewHost;

use super::{
    apply_jump, bottom_room, ShapedNumber, ShapedRow, State, TextViewer, BAR_WIDTH, GUTTER_GAP,
    GUTTER_PADDING, MIN_DIGITS, PADDING,
};

/// 字号（逻辑像素）换成排字用的物理像素。
pub(super) fn font_px(view: TextViewSettings, scale: f32) -> f32 {
    view.font_size() * scale
}

/// 一行字按字体分段（全角文字用界面字体，其余等宽）再按记号切开：每截的字、字体、记号种类。
pub(super) fn spans<'a>(
    content: &'a str,
    tokens: &[TextToken],
) -> Vec<(&'a str, FontStyle, Option<TokenKind>)> {
    let style = |wide: bool| FontStyle {
        monospace: !wide,
        ..FontStyle::default()
    };
    let mut spans = Vec::new();
    for (run, wide) in wide_script_runs(content) {
        let mut position = run.start;
        for token in tokens
            .iter()
            .filter(|token| token.range.start < run.end && token.range.end > run.start)
        {
            let start = token.range.start.max(run.start);
            let end = token.range.end.min(run.end);
            if start > position {
                spans.push((&content[position..start], style(wide), None));
            }
            spans.push((&content[start..end], style(wide), Some(token.kind)));
            position = end;
        }
        if position < run.end || run.is_empty() {
            spans.push((&content[position..run.end], style(wide), None));
        }
    }
    if spans.is_empty() {
        spans.push(("", style(false), None));
    }
    spans
}

/// 这一行里各处匹配的底色。匹配按起点排好，一处匹配最多跨两段，所以只要再看起点在这一行之前的最后一处。
fn match_marks(
    document: &TextPreviewDocument,
    row: &crate::text_document::TextRow,
    paragraph: &Paragraph,
) -> Vec<(Rect, bool)> {
    let matches = document.search_matches();
    if matches.is_empty() {
        return Vec::new();
    }
    let current = document.current_match();
    let first = matches
        .partition_point(|found| found.start.row < row.start)
        .saturating_sub(1);
    let mut marks = Vec::new();
    for found in &matches[first..] {
        if found.start.row > row.start {
            break;
        }
        let Some((from, to)) = columns_in_row(row, found.start, found.end) else {
            continue;
        };
        let is_current = current == Some(*found);
        marks.extend(
            paragraph
                .spans(from..to)
                .into_iter()
                .map(|rect| (rect, is_current)),
        );
    }
    marks
}

/// 匹配的底色：浅黄，当前那处橙；深色底上淡一点。
pub fn match_color(palette: &tondo_ui::Palette, current: bool) -> Color {
    let dark = palette.window.r + palette.window.g + palette.window.b < 1.5;
    match (current, dark) {
        (false, false) => Color::rgba(250.0 / 255.0, 204.0 / 255.0, 21.0 / 255.0, 0.38),
        (false, true) => Color::rgba(250.0 / 255.0, 204.0 / 255.0, 21.0 / 255.0, 0.24),
        (true, false) => Color::rgba(249.0 / 255.0, 115.0 / 255.0, 22.0 / 255.0, 0.55),
        (true, true) => Color::rgba(251.0 / 255.0, 146.0 / 255.0, 60.0 / 255.0, 0.55),
    }
}

fn mono() -> FontStyle {
    FontStyle {
        monospace: true,
        ..FontStyle::default()
    }
}

impl<H: PreviewHost> TextViewer<H> {
    /// 和文档、设置对上：换了文档从头来；字号、换行、缩放变了重排并留在看的那一行；文档发来新的跳转就照做。
    pub(super) fn sync(
        &mut self,
        cx: &mut LayoutCx<'_, H>,
        document: &TextPreviewDocument,
        own: Extent,
    ) {
        let scale = cx.scale();
        let view = self.view;
        let state = &mut self.state;
        if state.document != Some(document.id()) {
            *state = State {
                document: Some(document.id()),
                ..State::default()
            };
            state.position.anchor = document.rows().front().map_or(0, |row| row.start);
        }
        state.scale = scale;
        let shaped_for = (view, scale.to_bits());
        if state.shaped_for != Some(shaped_for) {
            let previous = state.position.line_height;
            // 一行多高按真排出来的量：和画的时候一样高。
            let probe = cx.text().rich_line(
                &[("0", FontStyle::from(FontWeight::Regular))],
                font_px(view, scale),
            );
            state.position.line_height = probe.height() / scale;
            if previous > 0.0 {
                state.position.pixel *= state.position.line_height / previous;
            }
            state.position.forget_heights();
            state.rows.clear();
            state.numbers.clear();
            state.widest = 0.0;
            state.scroll_x = 0.0;
            state.digits = 0;
            state.shaped_for = Some(shaped_for);
        }
        let digits = (document.largest_line_number().max(1).ilog10() as usize + 1).max(MIN_DIGITS);
        if state.digits != digits {
            state.digits = digits;
            let probe = cx
                .text()
                .rich_line(&[(&"0".repeat(digits), mono())], font_px(view, scale));
            state.gutter_width = (probe.width() / scale).ceil() + GUTTER_PADDING * 2.0;
            state.numbers.clear();
        }
        let logical = |physical: f32| physical / scale;
        state.text_width =
            (logical(own.width) - state.gutter_width - GUTTER_GAP - PADDING * 2.0 - BAR_WIDTH)
                .max(0.0);
        state.position.viewport_height =
            (logical(own.height) - PADDING - bottom_room(view)).max(0.0);
        if state.revision != Some(document.revision()) {
            state.revision = Some(document.revision());
            state.position.keep_heights_within(document);
        }
        if let Some(jump) = document.jump() {
            if state.jump != Some(jump.revision) {
                state.jump = Some(jump.revision);
                // 拖着的时候读到的可能只是路过的一处，滑块等最后那处到了再放。
                if !state.awaits_jump(document) {
                    state.thumb_waiting = None;
                }
                apply_jump(state, document, jump);
            }
        }
        if let Some(fraction) = state.thumb.take() {
            state.vertical.stop();
            let jump = match state.thumb_waiting {
                // 前一处还没读到：这一处排在它后面。就地滚过去的话，它到了又把画面带走。
                Some(_) => Some(state.position.jump_to_fraction(document, fraction as f32)),
                None => (state.position).scroll_to_fraction(document, fraction as f32),
            };
            state.thumb_waiting = jump.map(|_| fraction);
            state
                .outbox
                .extend(jump.map(TextViewerEvent::JumpRequested));
        }
        if let Some(fraction) = state.thumb_across.take() {
            state.horizontal.stop();
            state.scroll_x = fraction as f32 * state.max_scroll_x(view.wrap);
        }
        state.position.normalize(document);
        let (down, right) = std::mem::take(&mut state.pending);
        if down != 0.0 && state.position.scroll_by(document, down) != down {
            state.vertical.stop();
        }
        if right != 0.0 {
            let before = state.scroll_x;
            state.scroll_x = (before + right).clamp(0.0, state.max_scroll_x(view.wrap));
            if state.scroll_x - before != right {
                state.horizontal.stop();
            }
        }
    }

    /// 排看得见的行：仍在视口里的接着用，新进来的才排。从顶上那一行往下一行行排、按排出来的高度往下走，不先按估的
    /// 行高圈出一屏：超长行切成的一段换行后几百行高，按估的一屏要排几十段。
    pub(super) fn shape_rows(&mut self, cx: &mut LayoutCx<'_, H>, document: &TextPreviewDocument) {
        let view = self.view;
        let state = &mut self.state;
        let scale = state.scale;
        let wrap_width = view.wrap.then_some(state.text_width * scale);
        let mut previous = std::mem::take(&mut state.rows);
        let rows = document.rows();
        // 上面 sync 里 normalize 过：窗口里有行时顶上那一行一定是其中一行的起点。
        let mut index = match rows.is_empty() {
            true => 0,
            false => state
                .position
                .anchor_index(document)
                .expect("normalize 以后顶上那一行是窗口里一行的起点"),
        };
        let mut y = -state.position.pixel;
        while index < rows.len() && y < state.position.viewport_height {
            let row = &rows[index];
            index += 1;
            let tokens = document.row_tokens(row.start);
            let reused = previous
                .iter()
                .position(|shaped| {
                    shaped.start == row.start
                        && shaped.end == row.end
                        && shaped.colored == tokens.is_some()
                })
                .map(|at| previous.swap_remove(at));
            let mut shaped = match reused {
                Some(shaped) => shaped,
                None => {
                    let pieces = spans(&row.text, tokens.map_or(&[][..], |tokens| &tokens[..]));
                    let styled: Vec<(&str, FontStyle)> = pieces
                        .iter()
                        .map(|(text, style, _)| (*text, *style))
                        .collect();
                    let paragraph =
                        cx.text()
                            .rich_paragraph(&styled, font_px(view, scale), wrap_width);
                    state
                        .position
                        .note_height(row.start, paragraph.height() / scale);
                    state.widest = state.widest.max(paragraph.width() / scale);
                    ShapedRow {
                        start: row.start,
                        end: row.end,
                        colored: tokens.is_some(),
                        paragraph,
                        kinds: pieces.into_iter().map(|(_, _, kind)| kind).collect(),
                        marks: Vec::new(),
                        marks_revision: None,
                        y,
                    }
                }
            };
            shaped.y = y;
            if shaped.marks_revision != Some(document.revision()) {
                shaped.marks = match_marks(document, row, &shaped.paragraph);
                shaped.marks_revision = Some(document.revision());
            }
            y += state.position.row_height(row.start);
            if y > 0.0 {
                state.rows.push(shaped);
            }
        }
        state.scroll_x = state.scroll_x.min(state.max_scroll_x(view.wrap));

        let mut previous = std::mem::take(&mut state.numbers);
        let shaped: Vec<(u64, f32)> = state.rows.iter().map(|row| (row.start, row.y)).collect();
        for (start, y) in shaped {
            let Ok(index) = document.row_index(start) else {
                continue;
            };
            let row = &rows[index];
            let Some(number) = row.line_number.filter(|_| row.is_line_start()) else {
                continue;
            };
            let reused = previous
                .iter()
                .position(|shaped| shaped.start == start && shaped.number == number)
                .map(|at| previous.swap_remove(at));
            let mut entry = reused.unwrap_or_else(|| ShapedNumber {
                start,
                number,
                line: cx
                    .text()
                    .rich_line(&[(&(number + 1).to_string(), mono())], font_px(view, scale)),
                y,
            });
            entry.y = y;
            state.numbers.push(entry);
        }
    }
}
