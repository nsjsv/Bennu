//! Tondo 画的文本查看器：按需读的大文档（几个 GB 也一样）只排看得见的那几行。和 iced 版（`text_preview_viewer`）
//! 看的是同一份文档（[`TextPreviewDocument`]），行从文档的窗口里拿，窗口外的由引擎按报上去的可见范围补读。
//!
//! 位置见 [`RowPosition`]；滚轮、触控板的手感和滚动区一样（[`Glide`]）。代码按记号上色，颜色跟主题走；行号在左边，
//! 只在原始行的第一段写，还没数到的先空着。全角文字（汉字、假名）用界面字体，其余等宽。
//!
//! 这一版先能看、能滚、能跳：选字、复制、查找条、右键菜单、拖滑块、键盘翻页后面接着搬（见
//! `.trellis/tasks/12-14-tondo-preview-window/design.md`）。

use std::marker::PhantomData;
use std::path::PathBuf;
use std::time::Duration;

use tondo::{Axis, Color, FontStyle, FontWeight, Painter, Paragraph, Rect, TextLine};
use tondo_ui::glide::{Glide, WHEEL_STEP};
use tondo_ui::highlight::{TextToken, TokenKind};
use tondo_ui::{
    newer, Animation, Change, Constraints, Element, Event, EventCx, Extent, LayoutCx, PaintCx,
    Status, Widget,
};

use crate::panel_text::wide_script_runs;
use crate::preview_message::PreviewMessage;
use crate::row_position::RowPosition;
use crate::text_document::{
    JumpPlace, TextPreviewDocument, TextViewerEvent, TextViewport, ViewerJump,
};
use crate::text_view::TextViewSettings;
use crate::tondo_panel::PreviewHost;

/// 四周留白、行号栏左右的留白、行号栏和正文之间的空（逻辑像素），和 iced 版一样。
const PADDING: f32 = 8.0;
const GUTTER_PADDING: f32 = 8.0;
const GUTTER_GAP: f32 = 4.0;
/// 行号栏至少能放几位：一位数的栏太窄。
const MIN_DIGITS: usize = 2;

/// 停靠栏、预览窗口里的文本：`path` 是看的哪个文件（文档换成别的文件时不画旧的）。
pub(crate) fn text_viewer<H: PreviewHost>(path: PathBuf, view: TextViewSettings) -> TextViewer<H> {
    TextViewer {
        path,
        view,
        state: State::default(),
        _host: PhantomData,
    }
}

pub(crate) struct TextViewer<H> {
    path: PathBuf,
    view: TextViewSettings,
    state: State,
    _host: PhantomData<fn(&H)>,
}

#[derive(Default)]
struct State {
    document: Option<u64>,
    revision: Option<u64>,
    jump: Option<u64>,
    /// 按哪套设置、多大的缩放排的：变了全部重排。
    shaped_for: Option<(TextViewSettings, u32)>,
    position: RowPosition,
    /// 正文区多宽（逻辑像素）。
    text_width: f32,
    gutter_width: f32,
    digits: usize,
    /// 不换行时横着滚过多远、排过的行最宽多宽（只增不减，定能滚多远）。
    scroll_x: f32,
    widest: f32,
    rows: Vec<ShapedRow>,
    numbers: Vec<ShapedNumber>,
    /// 空文件时那一行灰字。
    empty: Option<TextLine>,
    vertical: Glide,
    horizontal: Glide,
    /// 动画推出来、等排版时（拿得到文档）再滚的距离。
    pending: (f32, f32),
    reported: Option<TextViewport>,
    /// 要交给引擎的事（排版时定下，下一个事件里交）。
    outbox: Vec<TextViewerEvent>,
    scale: f32,
}

/// 排好的一行：在文档里是哪段、排的时候有没有记号（记号后到要重排上色）、各截的颜色、离视口顶多远（逻辑像素）。
struct ShapedRow {
    start: u64,
    end: u64,
    colored: bool,
    paragraph: Paragraph,
    kinds: Vec<Option<TokenKind>>,
    y: f32,
}

struct ShapedNumber {
    start: u64,
    number: u64,
    line: TextLine,
    y: f32,
}

impl State {
    fn max_scroll_x(&self, wrap: bool) -> f32 {
        if wrap {
            0.0
        } else {
            (self.widest - self.text_width).max(0.0)
        }
    }
}

impl<H: PreviewHost> TextViewer<H> {
    fn document<'a>(&self, host: &'a H) -> Option<&'a TextPreviewDocument> {
        host.preview_engine()
            .text_preview_document
            .as_ref()
            .filter(|document| document.path() == self.path)
    }
}

/// 字号（逻辑像素）换成排字用的物理像素。
fn font_px(view: TextViewSettings, scale: f32) -> f32 {
    view.font_size() * scale
}

/// 一行字按字体分段（全角文字用界面字体，其余等宽）再按记号切开：每截的字、字体、记号种类。
fn spans<'a>(
    content: &'a str,
    tokens: &[TextToken],
) -> Vec<(&'a str, FontStyle, Option<TokenKind>)> {
    let style = |wide: bool| FontStyle {
        weight: FontWeight::Regular,
        italic: false,
        monospace: !wide,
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

impl<H: PreviewHost> TextViewer<H> {
    /// 和文档、设置对上：换了文档从头来；字号、换行、缩放变了重排并留在看的那一行；文档发来新的跳转就照做。
    fn sync(&mut self, cx: &mut LayoutCx<'_, H>, document: &TextPreviewDocument, own: Extent) {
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
            (logical(own.width) - state.gutter_width - GUTTER_GAP - PADDING * 2.0).max(0.0);
        state.position.viewport_height = (logical(own.height) - PADDING * 2.0).max(0.0);
        if state.revision != Some(document.revision()) {
            state.revision = Some(document.revision());
            state.position.keep_heights_within(document);
        }
        if let Some(jump) = document.jump() {
            if state.jump != Some(jump.revision) {
                state.jump = Some(jump.revision);
                apply_jump(state, document, jump);
            }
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
    fn shape_rows(&mut self, cx: &mut LayoutCx<'_, H>, document: &TextPreviewDocument) {
        let view = self.view;
        let state = &mut self.state;
        let scale = state.scale;
        let wrap_width = view.wrap.then_some(state.text_width * scale);
        let mut previous = std::mem::take(&mut state.rows);
        let rows = document.rows();
        let mut index = state.position.anchor_index(document).unwrap_or(rows.len());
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
                        y,
                    }
                }
            };
            shaped.y = y;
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

    /// 看得见的范围变了就排一条报告。滚着的时候（滚轮、触控板滑行）只在引擎用得上时报：每条报告都是一条应用消息。
    fn queue_report(&mut self, document: &TextPreviewDocument) {
        let state = &mut self.state;
        let rows = document.rows();
        let visible = state.position.visible(document);
        let (Some(first), Some(last)) = (visible.first(), visible.last()) else {
            return;
        };
        let viewport = TextViewport {
            first_row: rows[first.index].start,
            last_row: rows[last.index].start,
            at_bottom: state.position.at_bottom(document),
            cursor: None,
        };
        if state.reported == Some(viewport) {
            return;
        }
        let scrolling = state.vertical.moving() || state.horizontal.moving();
        let due = !scrolling
            || state
                .reported
                .is_none_or(|reported| reported.at_bottom != viewport.at_bottom)
            || document.wants_viewport(viewport);
        if due {
            state.reported = Some(viewport);
            state
                .outbox
                .push(TextViewerEvent::ViewportChanged(viewport));
        }
    }
}

fn mono() -> FontStyle {
    FontStyle {
        weight: FontWeight::Regular,
        italic: false,
        monospace: true,
    }
}

/// 跳转：顶到视口顶上、贴住底，或（搜索、跳行）看得见就不动、看不见放到视口约三分之一高处。
fn apply_jump(state: &mut State, document: &TextPreviewDocument, jump: ViewerJump) {
    let position = &mut state.position;
    let stays = jump.place == JumpPlace::Reveal
        && position.visible(document).iter().any(|entry| {
            document.rows()[entry.index].start == jump.row
                && entry.y >= 0.0
                && entry.y + entry.height <= position.viewport_height
        });
    if !stays {
        position.anchor = jump.row;
        position.pixel = 0.0;
    }
    let lift = match jump.place {
        JumpPlace::Bottom => f32::MAX / 4.0,
        JumpPlace::Reveal if !stays => -position.viewport_height / 3.0,
        JumpPlace::Top | JumpPlace::Reveal => 0.0,
    };
    position.normalize(document);
    position.scroll_by(document, lift);
    state.vertical.stop();
}

impl<H: PreviewHost> Widget<H> for TextViewer<H> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<H>>) -> Change {
        let incoming: TextViewer<H> = newer(newer_widget);
        let changed = self.path != incoming.path || self.view != incoming.view;
        self.path = incoming.path;
        self.view = incoming.view;
        // 文档的内容在应用里：每次重新描述都可能换了窗口、来了记号、跳了，排一次版对一对。
        if changed {
            Change::LAYOUT | Change::PAINT
        } else {
            Change::LAYOUT
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, H>, constraints: Constraints) -> Extent {
        let own = constraints.max;
        let host = cx.app();
        let Some(document) = self.document(host) else {
            self.state.rows.clear();
            self.state.numbers.clear();
            return own;
        };
        self.sync(cx, document, own);
        if document.is_empty() {
            self.state.rows.clear();
            self.state.numbers.clear();
            if self.state.empty.is_none() {
                let line = cx.text().line(
                    &bennu_localization::tr!("(empty file)"),
                    font_px(self.view, self.state.scale),
                    FontWeight::Regular,
                );
                self.state.empty = Some(line);
            }
        } else {
            self.state.empty = None;
            self.shape_rows(cx, document);
        }
        self.queue_report(document);
        if !self.state.outbox.is_empty() {
            // 排版时改不了应用：要一个叫醒，在事件里交。
            cx.animate();
        }
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let state = &self.state;
        let bounds = cx.bounds;
        let scale = cx.scale;
        let px = |logical: f32| (logical * scale).round() as i32;
        let palette = &cx.theme.palette;
        let gutter = Rect::new(bounds.x, bounds.y, px(state.gutter_width), bounds.height);
        let text_left = bounds.x + px(state.gutter_width + GUTTER_GAP + PADDING);
        let text_top = bounds.y + px(PADDING);
        let text_area = Rect::new(
            text_left,
            text_top,
            (bounds.right() - px(PADDING) - text_left).max(0),
            (bounds.bottom() - px(PADDING) - text_top).max(0),
        );
        if let Some(empty) = &state.empty {
            empty.draw(painter, cx.text, text_area.x, text_area.y, palette.faint);
            return;
        }
        {
            let mut clipped = painter.clipped(text_area);
            for row in &state.rows {
                let colors: Vec<Color> = row
                    .kinds
                    .iter()
                    .map(|kind| kind.map_or(palette.text, |kind| palette.syntax(kind)))
                    .collect();
                row.paragraph.draw_spans(
                    &mut clipped,
                    cx.text,
                    (text_area.x - px(state.scroll_x), text_area.y + px(row.y)),
                    &colors,
                );
            }
        }
        let mut numbers = painter.clipped(Rect::new(
            gutter.x,
            text_area.y,
            gutter.width,
            text_area.height,
        ));
        for number in &state.numbers {
            let right = gutter.right() - px(GUTTER_PADDING);
            let x = right - number.line.width().round() as i32;
            number.line.draw(
                &mut numbers,
                cx.text,
                x,
                text_area.y + px(number.y),
                palette.muted,
            );
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let state = &mut self.state;
        let down = state.vertical.step(seconds) as f32;
        let right = state.horizontal.step(seconds) as f32;
        state.pending.0 += down;
        state.pending.1 += right;
        let moved = down != 0.0 || right != 0.0;
        Animation {
            change: if moved {
                Change::LAYOUT | Change::PAINT
            } else {
                Change::NONE
            },
            running: state.vertical.moving() || state.horizontal.moving(),
            wake: (!state.outbox.is_empty()).then_some(Duration::ZERO),
            ..Animation::IDLE
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, H>) -> Status {
        let state = &mut self.state;
        let status = match *event {
            Event::Scroll { axis, delta, .. } => {
                let glide = match axis {
                    Axis::Vertical => &mut state.vertical,
                    Axis::Horizontal => &mut state.horizontal,
                };
                glide.wheel(delta, WHEEL_STEP, cx.scale(), cx.now());
                cx.invalidate(Change::ANIMATE);
                Status::Handled
            }
            Event::Wake => Status::Ignored,
            _ => Status::Ignored,
        };
        if !state.outbox.is_empty() {
            let events = std::mem::take(&mut state.outbox);
            cx.update(move |host| {
                for event in events {
                    host.dispatch_preview(PreviewMessage::TextViewer(event));
                }
            });
        }
        status
    }

    fn pointer_shape(&self) -> tondo_ui::PointerShape {
        tondo_ui::PointerShape::Text
    }
}

impl<H: PreviewHost> From<TextViewer<H>> for Element<H> {
    fn from(viewer: TextViewer<H>) -> Self {
        Element::new(viewer)
    }
}

#[cfg(test)]
#[path = "tondo_text_viewer_tests.rs"]
mod tests;
