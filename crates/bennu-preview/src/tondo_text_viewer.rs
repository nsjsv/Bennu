//! Tondo 画的文本查看器：按需读的大文档（几个 GB 也一样）只排看得见的那几行。行从文档
//! （[`TextPreviewDocument`]）的窗口里拿，窗口外的由引擎按报上去的可见范围补读。
//!
//! 位置见 [`RowPosition`]；滚轮、触控板的手感和滚动区一样（[`Glide`]）。代码按记号上色，颜色跟主题走；行号在左边，
//! 只在原始行的第一段写，还没数到的先空着。全角文字（汉字、假名）用界面字体，其余等宽。
//!
//! 点一下放光标、拖着选、双击选词、三击选一段、Shift 点着扩选；选好的写进主选区（中键粘贴），Ctrl+C 复制（选到窗口
//! 外的交给引擎后台读）、Ctrl+A 全选（全选不把整篇读进来：选的是从文件头到文件尾两个位置）。键盘：上下滚一行、
//! 翻页、Home/End 到头到尾，Ctrl+F 查找、Ctrl+G 跳行、F3 下一处，Ctrl+加减 0 改字号、Alt+Z 换行；Esc 先关查找条再
//! 取消选区。查找条本身、右键菜单、拖滑块后面接着搬（见 `.trellis/tasks/12-14-tondo-preview-window/design.md`）。

use std::cell::Cell;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tondo::{
    Axis, Color, FontStyle, FontWeight, Key, KeyInput, Painter, Paragraph, PointerButton, Rect,
    TextLine, TextSystem, Transfer,
};
use tondo_ui::glide::{Glide, WHEEL_STEP};
use tondo_ui::highlight::{TextToken, TokenKind};
use tondo_ui::{
    newer, scroll_bar, Animation, Change, Children, Constraints, EditCommand, EditMenu, Editing,
    Element, Event, EventCx, Extent, LayoutCx, PaintCx, Status, Widget,
};

use crate::panel_text::wide_script_runs;
use crate::preview_message::PreviewMessage;
use crate::row_position::RowPosition;
use crate::text_document::{
    ClipboardTarget, FindEvent, JumpPlace, SearchDirection, TextJump, TextPosition,
    TextPreviewDocument, TextRow, TextViewerEvent, TextViewport, ViewerJump,
};
use crate::text_preview_viewer::{columns_in_row, selection_text, word_range};
use crate::text_view::{TextViewChange, TextViewSettings};
use crate::tondo_panel::PreviewHost;

/// 四周留白、行号栏左右的留白、行号栏和正文之间的空（逻辑像素）。
const PADDING: f32 = 8.0;
const GUTTER_PADDING: f32 = 8.0;
const GUTTER_GAP: f32 = 4.0;
/// 行号栏至少能放几位：一位数的栏太窄。
const MIN_DIGITS: usize = 2;
/// 按下以后挪这么远（逻辑像素）才算拖：点一下手抖了不带出选区。
const DRAG_THRESHOLD: f64 = 3.0;
/// 两下之间离得比这近（逻辑像素）才算连着点。
const MULTI_CLICK_DISTANCE: f64 = 6.0;
/// 拖着选到了上下边外面：每出去 1 逻辑像素每秒滚这么多，最快这么多。
const AUTOSCROLL_GAIN: f32 = 20.0;
const AUTOSCROLL_MAX: f32 = 4000.0;
/// 搜索框里预先填上的选中文字最多多长。
const SEED_MAX_BYTES: usize = 200;
/// 翻一页翻看得见的这么多：留一截上一屏的，读着接得上。
const PAGE_SHARE: f32 = 0.9;
/// 右边留给滚动条的一条多宽（逻辑像素），和滚动区一样：字不伸进去，滑块不盖字。
const BAR_WIDTH: f32 = 14.0;

/// 停靠栏、预览窗口里的文本：`path` 是看的哪个文件（文档换成别的文件时不画旧的）。
pub(crate) fn text_viewer<H: PreviewHost>(path: PathBuf, view: TextViewSettings) -> TextViewer<H> {
    TextViewer {
        path,
        view,
        find_open: false,
        state: State::default(),
        _host: PhantomData,
    }
}

pub(crate) struct TextViewer<H> {
    path: PathBuf,
    view: TextViewSettings,
    /// 上面的查找条开着：关掉的那一下把键盘拿回来。
    find_open: bool,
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
    /// 排好的行按多宽折的（逻辑像素），不折行时没有：变了重新折行。
    wrapped_at: Option<f32>,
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
    /// 光标（选择的那一头）和选区的另一头；两头一样就是没选。
    cursor: Option<TextPosition>,
    anchor: Option<TextPosition>,
    press: Option<Press>,
    /// 上一下按在哪、什么时候、连着点了几下。
    last_click: Option<(Instant, f64, f64, u8)>,
    /// 拖着选到了边外：每秒自动滚多少（逻辑像素，往上是负的）。
    autoscroll: f32,
    /// 拖着选时指针在正文区里的位置（逻辑像素，已经夹进正文区）：自动滚的每一帧按它重新放光标。
    drag_at: (f32, f32),
    /// 滚动条拖到了哪（滚动条交回来，排版时照着滚）。
    thumb: Rc<Cell<Option<f32>>>,
    /// 拖到了窗口外、等引擎读过来的这一阵，滑块先画在拖到的地方。
    thumb_waiting: Option<f32>,
    /// 滚动条这个子控件已经建了。
    bar_made: bool,
    /// 右键菜单：复制、全选（只用鼠标的人靠它复制）。
    menu: EditMenu,
}

/// 事件里要窗口、框架做的事：看文档的时候借着应用，借完了再做。
#[derive(Default)]
struct Effects {
    copy: Option<String>,
    primary: Option<String>,
    change: Change,
    focus: bool,
    capture: bool,
}

/// 按着主键：按在哪（窗口物理像素）、连着点了几下、挪够远开始拖了没有。
#[derive(Clone, Copy)]
struct Press {
    at: (f64, f64),
    clicks: u8,
    dragging: bool,
}

/// 排好的一行：在文档里是哪段、排的时候有没有记号（记号后到要重排上色）、各截的颜色、离视口顶多远（逻辑像素）。
struct ShapedRow {
    start: u64,
    end: u64,
    colored: bool,
    paragraph: Paragraph,
    kinds: Vec<Option<TokenKind>>,
    /// 搜索匹配的底色（物理像素，相对这一行左上角），是不是当前那处；按文档的版本记，搜索变了才重算。
    marks: Vec<(Rect, bool)>,
    marks_revision: Option<u64>,
    y: f32,
}

struct ShapedNumber {
    start: u64,
    number: u64,
    line: TextLine,
    y: f32,
}

impl State {
    /// 正文区左上角在控件里的位置（逻辑像素）。
    fn text_origin(&self) -> (f32, f32) {
        (self.gutter_width + GUTTER_GAP + PADDING, PADDING)
    }

    /// 非空选区的两头，按先后排好。
    fn selected(&self) -> Option<(TextPosition, TextPosition)> {
        let (anchor, cursor) = self.anchor.zip(self.cursor)?;
        (anchor != cursor).then(|| ordered(anchor, cursor))
    }

    /// 正文区里 `(x, y)`（逻辑像素，x 已经加上横着滚过的）落在哪个字前面。在最后一行下面算最后一行行尾。
    fn hit(&self, x: f32, y: f32) -> Option<TextPosition> {
        let mut last = None;
        for row in &self.rows {
            if y < row.y {
                break;
            }
            let height = self.position.row_height(row.start);
            if y < row.y + height {
                let column = row.paragraph.hit(x * self.scale, (y - row.y) * self.scale);
                return Some(TextPosition {
                    row: row.start,
                    column,
                });
            }
            last = Some(TextPosition {
                row: row.start,
                column: row.paragraph.text().len(),
            });
        }
        last
    }

    /// 要引擎跳的还没跳完：没交出去的、交了还在读的。
    fn awaits_jump(&self, document: &TextPreviewDocument) -> bool {
        document.is_jumping()
            || (self.outbox.iter()).any(|event| matches!(event, TextViewerEvent::JumpRequested(_)))
    }

    fn max_scroll_x(&self, wrap: bool) -> f32 {
        if wrap {
            0.0
        } else {
            (self.widest - self.text_width).max(0.0)
        }
    }
}

impl<H: PreviewHost> TextViewer<H> {
    /// 上面的查找条开着没有：关掉时键盘回到正文。
    pub(crate) fn find_open(mut self, open: bool) -> Self {
        self.find_open = open;
        self
    }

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

impl State {
    /// 排一行，记下它多高、多宽。放在哪由 `shape_rows` 定。
    fn shape_row<H: PreviewHost>(
        &mut self,
        cx: &mut LayoutCx<'_, H>,
        view: TextViewSettings,
        document: &TextPreviewDocument,
        row: &TextRow,
    ) -> ShapedRow {
        let scale = self.scale;
        let tokens = document.row_tokens(row.start);
        let pieces = spans(&row.text, tokens.map_or(&[][..], |tokens| &tokens[..]));
        let styled: Vec<(&str, FontStyle)> = pieces
            .iter()
            .map(|(text, style, _)| (*text, *style))
            .collect();
        let wrap_width = self.wrapped_at.map(|width| width * scale);
        let paragraph = cx
            .text()
            .rich_paragraph(&styled, font_px(view, scale), wrap_width);
        self.note_size(row.start, &paragraph);
        ShapedRow {
            start: row.start,
            end: row.end,
            colored: tokens.is_some(),
            paragraph,
            kinds: pieces.into_iter().map(|(_, _, kind)| kind).collect(),
            marks: Vec::new(),
            marks_revision: None,
            y: 0.0,
        }
    }

    /// 排好的行改按现在的宽折行。
    fn rewrap_rows(&mut self, text: &mut TextSystem) {
        let Some(width) = self.wrapped_at else {
            return;
        };
        let mut rows = std::mem::take(&mut self.rows);
        for row in &mut rows {
            row.paragraph.rewrap(text, width * self.scale);
            row.marks_revision = None;
            self.note_size(row.start, &row.paragraph);
        }
        self.rows = rows;
    }

    fn note_size(&mut self, start: u64, paragraph: &Paragraph) {
        self.position
            .note_height(start, paragraph.height() / self.scale);
        self.widest = self.widest.max(paragraph.width() / self.scale);
    }
}

impl<H: PreviewHost> TextViewer<H> {
    /// 和文档、设置对上：换了文档从头来；字号、换行、缩放、折行的宽变了重排，看着的那几个字留在顶上；文档发来新的跳转
    /// 就照做。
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
        let passed = state.position.passed();
        let reshape = state.shaped_for != Some((view, scale.to_bits()));
        if reshape {
            state.shaped_for = Some((view, scale.to_bits()));
            state.rows.clear();
            // 一行多高按真排出来的量：和画的时候一样高。
            let probe = cx.text().rich_line(
                &[("0", FontStyle::from(FontWeight::Regular))],
                font_px(view, scale),
            );
            state.position.line_height = probe.height() / scale;
            state.digits = 0;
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
        let wrap_at = view.wrap.then_some(state.text_width);
        if reshape || state.wrapped_at != wrap_at {
            state.wrapped_at = wrap_at;
            state.position.forget_heights();
            state.widest = 0.0;
            state.scroll_x = 0.0;
            state.rewrap_rows(cx.text());
            // 顶上那一行现在多高定了，才放得回原来看到的地方。
            let top = state.position.anchor;
            if state.rows.iter().all(|row| row.start != top) {
                if let Some(index) = state.position.anchor_index(document) {
                    let row = state.shape_row(cx, view, document, &document.rows()[index]);
                    state.rows.push(row);
                }
            }
            state.position.pixel = passed * state.position.row_height(top);
        }
        state.position.viewport_height = (logical(own.height) - PADDING * 2.0).max(0.0);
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
                Some(_) => Some(state.position.jump_to_fraction(document, fraction)),
                None => state.position.scroll_to_fraction(document, fraction),
            };
            state.thumb_waiting = jump.map(|_| fraction);
            state
                .outbox
                .extend(jump.map(TextViewerEvent::JumpRequested));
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
            let mut shaped = reused.unwrap_or_else(|| state.shape_row(cx, view, document, row));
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

    /// 右边的滚动条：滑块按位置、看得见的占多少摆，拖到哪交回来（排版时照着滚）。
    fn place_bar(&mut self, cx: &mut LayoutCx<'_, H>, document: &TextPreviewDocument, own: Extent) {
        let Some(&bar) = cx.children().first() else {
            return;
        };
        let state = &self.state;
        let fraction = state
            .thumb_waiting
            .unwrap_or_else(|| state.position.fraction(document));
        let share = if document.is_empty() {
            1.0
        } else {
            state.position.share(document)
        };
        let dragged = state.thumb.clone();
        let element = scroll_bar(f64::from(fraction), f64::from(share))
            .on_drag(move |_host: &mut H, at| dragged.set(Some(at as f32)));
        let bar = cx.update_child(bar, element.into());
        let width = cx.px(BAR_WIDTH);
        cx.measure(bar, Constraints::tight(width, own.height));
        cx.place(bar, own.width - width, 0.0);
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
            cursor: state.cursor,
        };
        if state.reported == Some(viewport) {
            return;
        }
        let scrolling =
            state.vertical.moving() || state.horizontal.moving() || state.autoscroll != 0.0;
        let due = !scrolling
            || state.reported.is_none_or(|reported| {
                reported.at_bottom != viewport.at_bottom || reported.cursor != viewport.cursor
            })
            || document.wants_viewport(viewport);
        if due {
            state.reported = Some(viewport);
            state
                .outbox
                .push(TextViewerEvent::ViewportChanged(viewport));
        }
    }
}

impl<H: PreviewHost> TextViewer<H> {
    /// 看完文档、做完要窗口和框架做的事，再把排版时定下要交给引擎的事交了。
    fn finish(&mut self, cx: &mut EventCx<'_, H>, effects: Effects, status: Status) -> Status {
        if let Some(text) = effects.copy {
            cx.copy(Transfer::Text(text));
        }
        if let Some(text) = effects.primary {
            cx.select_primary(&text);
        }
        if effects.focus {
            cx.request_focus();
        }
        if effects.capture {
            cx.capture_pointer();
        }
        if effects.change != Change::NONE {
            cx.invalidate(effects.change);
        }
        if !self.state.outbox.is_empty() {
            let events = std::mem::take(&mut self.state.outbox);
            cx.update(move |host| {
                for event in events {
                    host.dispatch_preview(PreviewMessage::TextViewer(event));
                }
            });
        }
        status
    }
}

/// 选好了：写主选区（中键粘贴）。选到窗口外的交给引擎后台读；太大的不写，也不提示。
fn publish_primary(
    state: &mut State,
    document: Option<&TextPreviewDocument>,
    effects: &mut Effects,
) {
    write_selection(state, document, effects, ClipboardTarget::Primary);
}

/// 把选中的写到剪贴板或主选区：全在窗口里的直接拼出来，有一头在窗口外的让引擎读。
fn write_selection(
    state: &mut State,
    document: Option<&TextPreviewDocument>,
    effects: &mut Effects,
    target: ClipboardTarget,
) {
    let (Some((from, to)), Some(document)) = (state.selected(), document) else {
        return;
    };
    if !TextPreviewDocument::copy_fits(from, to) {
        match target {
            ClipboardTarget::Standard => state.outbox.push(TextViewerEvent::CopyRefused),
            // 一选就写的主选区不打扰人。
            ClipboardTarget::Primary => {}
        }
        return;
    }
    match selection_text(document, from, to) {
        Some(text) if text.is_empty() => {}
        Some(text) => match target {
            ClipboardTarget::Standard => effects.copy = Some(text),
            ClipboardTarget::Primary => effects.primary = Some(text),
        },
        None => state
            .outbox
            .push(TextViewerEvent::CopyRequested { from, to, target }),
    }
}

/// 拿着键盘焦点时按的键。用不上的交给外面（宿主关窗口的 Esc、切换文件的方向键）。
fn key(
    state: &mut State,
    document: &TextPreviewDocument,
    input: &KeyInput,
    effects: &mut Effects,
) -> Status {
    let modifiers = input.modifiers;
    let text = input.text.as_deref().map(str::to_ascii_lowercase);
    let find = |event| TextViewerEvent::Find(event);
    let event = match (input.key, text.as_deref()) {
        (Key::Escape, _) => {
            if document.find_bar().is_some() {
                Some(find(FindEvent::Close))
            } else if state.selected().is_some() {
                state.anchor = state.cursor;
                effects.change |= Change::PAINT;
                return Status::Handled;
            } else {
                return Status::Ignored;
            }
        }
        (Key::Function(3), _) => Some(find(FindEvent::Step(if modifiers.shift {
            SearchDirection::Backward
        } else {
            SearchDirection::Forward
        }))),
        (_, Some("f")) if modifiers.ctrl => Some(find(FindEvent::OpenSearch {
            seed: seed(state, document),
        })),
        (_, Some("g")) if modifiers.ctrl => Some(find(FindEvent::OpenGoto)),
        (_, Some("=" | "+")) if modifiers.ctrl => {
            Some(TextViewerEvent::ChangeView(TextViewChange::ZoomIn))
        }
        (_, Some("-" | "_")) if modifiers.ctrl => {
            Some(TextViewerEvent::ChangeView(TextViewChange::ZoomOut))
        }
        (_, Some("0")) if modifiers.ctrl => {
            Some(TextViewerEvent::ChangeView(TextViewChange::ZoomReset))
        }
        (_, Some("z")) if modifiers.alt && !modifiers.ctrl => {
            Some(TextViewerEvent::ChangeView(TextViewChange::ToggleWrap))
        }
        (_, Some("c")) if modifiers.ctrl => {
            write_selection(state, Some(document), effects, ClipboardTarget::Standard);
            return Status::Handled;
        }
        (_, Some("a")) if modifiers.ctrl => {
            select_all(state, document, effects);
            return Status::Handled;
        }
        (Key::Home, _) => Some(TextViewerEvent::JumpRequested(TextJump::Start)),
        (Key::End, _) => Some(TextViewerEvent::JumpRequested(TextJump::End)),
        (Key::Up | Key::Down | Key::PageUp | Key::PageDown, _) => {
            let line = state.position.line_height;
            let page = state.position.viewport_height * PAGE_SHARE;
            let distance = match input.key {
                Key::Up => -line,
                Key::Down => line,
                Key::PageUp => -page,
                _ => page,
            };
            state.pending.0 += distance;
            effects.change |= Change::LAYOUT | Change::PAINT;
            return Status::Handled;
        }
        _ => None,
    };
    match event {
        Some(event) => {
            state.outbox.push(event);
            Status::Handled
        }
        None => Status::Ignored,
    }
}

/// 全选是从文件头到文件尾两个位置，不把整篇读进来。
fn select_all(state: &mut State, document: &TextPreviewDocument, effects: &mut Effects) {
    state.anchor = Some(TextPosition { row: 0, column: 0 });
    state.cursor = Some(TextPosition {
        row: document.len(),
        column: 0,
    });
    publish_primary(state, Some(document), effects);
    effects.change |= Change::PAINT;
}

/// 打开搜索时预先填上的：选区在一段之内、不太长时选的那几个字。
fn seed(state: &State, document: &TextPreviewDocument) -> Option<String> {
    let (from, to) = state.selected()?;
    if from.row != to.row {
        return None;
    }
    // 选区那一段可能已经滚出读进来的窗口了：那就不预先填。
    let index = document.row_index(from.row).ok()?;
    let text = &document.rows()[index].text;
    let low = text.floor_char_boundary(from.column);
    let high = text.floor_char_boundary(to.column);
    (high - low <= SEED_MAX_BYTES && low < high).then(|| text[low..high].to_owned())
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
pub(crate) fn match_color(palette: &tondo_ui::Palette, current: bool) -> Color {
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
        weight: FontWeight::Regular,
        italic: false,
        monospace: true,
    }
}

/// 跳转：顶到视口顶上、贴住底，或（搜索、跳行）看得见就不动、看不见放到视口约三分之一高处；带光标时光标移过去、
/// 选区清掉。
fn apply_jump(state: &mut State, document: &TextPreviewDocument, jump: ViewerJump) {
    if let Some(cursor) = jump.cursor {
        state.cursor = Some(cursor);
        state.anchor = None;
    }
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

fn ordered(a: TextPosition, b: TextPosition) -> (TextPosition, TextPosition) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

impl<H: PreviewHost> Widget<H> for TextViewer<H> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<H>>) -> Change {
        let incoming: TextViewer<H> = newer(newer_widget);
        let find_closed = self.find_open && !incoming.find_open;
        self.path = incoming.path;
        self.view = incoming.view;
        self.find_open = incoming.find_open;
        // 文档的内容在应用里：每次重新描述都可能换了窗口、来了记号、跳了，排一次版对一对；字是自己画的，要一起重画。
        let mut change = Change::LAYOUT | Change::PAINT;
        if find_closed {
            change |= Change::FOCUS;
        }
        change
    }

    fn children(&mut self, _app: &H) -> Children<H> {
        if self.state.bar_made {
            return Children::Keep;
        }
        self.state.bar_made = true;
        Children::New(vec![scroll_bar(0.0, 1.0).into()])
    }

    /// 占满给的地方（和查找条一起竖着排时占剩下的）。
    fn frame(&self) -> tondo_ui::Frame {
        tondo_ui::Frame {
            width: tondo_ui::fill(),
            height: tondo_ui::fill(),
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
            // 拖着选、自动滚着：滚过去以后光标跟着指针落到新露出来的那一行。
            let state = &mut self.state;
            if state.autoscroll != 0.0 && state.press.is_some_and(|press| press.dragging) {
                let (x, y) = state.drag_at;
                if let Some(at) = state.hit(x + state.scroll_x, y) {
                    state.cursor = Some(at);
                }
            }
        }
        self.queue_report(document);
        self.place_bar(cx, document, own);
        self.state.menu.sync_labels(cx);
        let has_selection = self.state.selected().is_some();
        cx.set_float(self.state.menu.panel(Editing::ReadOnly, has_selection));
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
                let origin = (text_area.x - px(state.scroll_x), text_area.y + px(row.y));
                for (rect, current) in &row.marks {
                    clipped.fill_rect(
                        rect.translate(origin.0, origin.1),
                        match_color(palette, *current),
                    );
                }
            }
            if let Some((from, to)) = state.selected() {
                for row in &state.rows {
                    let length = row.paragraph.text().len();
                    let low = match from.row.cmp(&row.start) {
                        std::cmp::Ordering::Less => 0,
                        std::cmp::Ordering::Equal => from.column.min(length),
                        std::cmp::Ordering::Greater => continue,
                    };
                    let high = match to.row.cmp(&row.start) {
                        std::cmp::Ordering::Greater => length,
                        std::cmp::Ordering::Equal => to.column.min(length),
                        std::cmp::Ordering::Less => continue,
                    };
                    let origin = (text_area.x - px(state.scroll_x), text_area.y + px(row.y));
                    for span in row.paragraph.spans(low..high) {
                        clipped.fill_rect(span.translate(origin.0, origin.1), palette.selection);
                    }
                }
            }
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
        // 光标所在的那一行，行号用正文色，其余淡一级。
        let cursor_line = state.cursor.and_then(|cursor| {
            let row = state.rows.iter().find(|row| row.start == cursor.row)?;
            state
                .numbers
                .iter()
                .filter(|number| number.start <= row.start)
                .map(|number| number.start)
                .max()
        });
        for number in &state.numbers {
            let right = gutter.right() - px(GUTTER_PADDING);
            let x = right - number.line.width().round() as i32;
            number.line.draw(
                &mut numbers,
                cx.text,
                x,
                text_area.y + px(number.y),
                if cursor_line == Some(number.start) {
                    palette.text
                } else {
                    palette.muted
                },
            );
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let state = &mut self.state;
        let autoscroll = state.autoscroll * seconds.min(0.05) as f32;
        let down = state.vertical.step(seconds) as f32 + autoscroll;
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
            running: state.vertical.moving()
                || state.horizontal.moving()
                || state.autoscroll != 0.0,
            wake: (!state.outbox.is_empty()).then_some(Duration::ZERO),
            ..Animation::IDLE
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, H>) -> Status {
        let (bounds, scale, now) = (cx.bounds(), f64::from(cx.scale()), cx.now());
        let (modifiers, double_click) = (cx.modifiers(), cx.double_click());
        let mut effects = Effects::default();
        let document = self.document(cx.app());
        let state = &mut self.state;
        // 窗口物理像素换成正文区里的逻辑像素（x 加上横着滚过的）。
        let (left, top) = state.text_origin();
        let local = |x: f64, y: f64| {
            (
                ((x - f64::from(bounds.x)) / scale) as f32 - left,
                ((y - f64::from(bounds.y)) / scale) as f32 - top,
            )
        };
        if let Some(command) = EditCommand::of(event) {
            match command {
                EditCommand::Copy => {
                    write_selection(state, document, &mut effects, ClipboardTarget::Standard)
                }
                EditCommand::SelectAll => {
                    if let Some(document) = document {
                        select_all(state, document, &mut effects);
                    }
                }
                EditCommand::Cut | EditCommand::Paste => {}
            }
            return self.finish(cx, effects, Status::Handled);
        }
        if let Event::PointerPressed {
            x,
            y,
            button: PointerButton::Secondary,
        } = *event
        {
            // 点在选区外：光标移到点的地方（选区清掉），菜单里的「复制」跟着变灰。
            let (text_x, text_y) = local(x, y);
            if let Some(at) = state.hit(text_x + state.scroll_x, text_y) {
                let inside = state
                    .selected()
                    .is_some_and(|(from, to)| from <= at && at <= to);
                if !inside {
                    state.cursor = Some(at);
                    state.anchor = None;
                }
            }
            effects.focus = true;
            effects.change |= Change::PAINT;
        }
        let state = &mut self.state;
        if state.menu.open_on(event, cx) || state.menu.close_on(event, cx) {
            return self.finish(cx, effects, Status::Handled);
        }
        let document = self.document(cx.app());
        let state = &mut self.state;
        let status = match *event {
            Event::Scroll { axis, delta, .. } if modifiers.ctrl => {
                let upward = matches!(
                    delta,
                    tondo::ScrollDelta::Steps(steps) | tondo::ScrollDelta::Pixels(steps)
                        if steps < 0.0
                );
                if axis == Axis::Vertical && delta != tondo::ScrollDelta::Released {
                    state.outbox.push(TextViewerEvent::ChangeView(if upward {
                        TextViewChange::ZoomIn
                    } else {
                        TextViewChange::ZoomOut
                    }));
                }
                Status::Handled
            }
            Event::Scroll { axis, delta, .. } => {
                let glide = match axis {
                    Axis::Vertical => &mut state.vertical,
                    Axis::Horizontal => &mut state.horizontal,
                };
                glide.wheel(delta, WHEEL_STEP, scale as f32, now);
                effects.change |= Change::ANIMATE;
                Status::Handled
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                let (text_x, text_y) = local(x, y);
                let chained = state.last_click.is_some_and(|(at, last_x, last_y, _)| {
                    now.saturating_duration_since(at) <= double_click
                        && (x - last_x).abs() <= MULTI_CLICK_DISTANCE * scale
                        && (y - last_y).abs() <= MULTI_CLICK_DISTANCE * scale
                });
                let clicks = match state.last_click {
                    Some((_, _, _, count)) if chained => count % 3 + 1,
                    _ => 1,
                };
                state.last_click = Some((now, x, y, clicks));
                let hit = state.hit(text_x + state.scroll_x, text_y);
                let extend = modifiers.shift && clicks == 1 && state.cursor.is_some();
                match (hit, document) {
                    (Some(at), _) if extend => {
                        if state.anchor.is_none() {
                            state.anchor = state.cursor;
                        }
                        state.cursor = Some(at);
                    }
                    (Some(at), Some(document)) => {
                        // 点中的那一段是上次排版时窗口里的；这之间引擎可能换了窗口（还没重排），那一段不在了就
                        // 当作空的一段，双击、三击只放光标。
                        let text = document
                            .row_index(at.row)
                            .ok()
                            .map_or("", |index| document.rows()[index].text.as_str());
                        let (from, to) = match clicks {
                            1 => (at.column, at.column),
                            2 => word_range(text, at.column),
                            // 三击选点中的那一段（超长行切开的段各自算一段）。
                            _ => (0, text.len()),
                        };
                        state.anchor = Some(TextPosition {
                            row: at.row,
                            column: from,
                        });
                        state.cursor = Some(TextPosition {
                            row: at.row,
                            column: to,
                        });
                    }
                    _ => {
                        state.cursor = None;
                        state.anchor = None;
                    }
                }
                state.press = Some(Press {
                    at: (x, y),
                    clicks,
                    dragging: false,
                });
                if clicks > 1 {
                    publish_primary(state, document, &mut effects);
                }
                effects.focus = true;
                effects.capture = true;
                effects.change |= Change::PAINT | Change::LAYOUT;
                Status::Handled
            }
            Event::PointerMoved { x, y } => {
                let Some(mut press) = state.press.filter(|press| press.clicks == 1) else {
                    return self.finish(cx, effects, Status::Ignored);
                };
                if !press.dragging {
                    let (dx, dy) = ((x - press.at.0) / scale, (y - press.at.1) / scale);
                    if dx * dx + dy * dy < DRAG_THRESHOLD * DRAG_THRESHOLD {
                        return self.finish(cx, effects, Status::Handled);
                    }
                    press.dragging = true;
                    state.press = Some(press);
                    if state.anchor.is_none() {
                        state.anchor = state.cursor;
                    }
                }
                let (text_x, text_y) = local(x, y);
                let height = state.position.viewport_height;
                let below = text_y - (height - 1.0);
                state.autoscroll = if text_y < 0.0 {
                    (text_y * AUTOSCROLL_GAIN).max(-AUTOSCROLL_MAX)
                } else if below > 0.0 {
                    (below * AUTOSCROLL_GAIN).min(AUTOSCROLL_MAX)
                } else {
                    0.0
                };
                state.drag_at = (
                    text_x.clamp(0.0, state.text_width),
                    text_y.clamp(0.0, (height - 1.0).max(0.0)),
                );
                let (at_x, at_y) = state.drag_at;
                if let Some(at) = state.hit(at_x + state.scroll_x, at_y) {
                    state.cursor = Some(at);
                }
                // 重排一次：光标挪了要报给引擎（状态栏写着第几行）。
                effects.change |= Change::PAINT | Change::LAYOUT | Change::ANIMATE;
                Status::Handled
            }
            Event::PointerReleased {
                button: PointerButton::Primary,
                ..
            } if state.press.is_some() => {
                let dragged = state.press.take().is_some_and(|press| press.dragging);
                state.autoscroll = 0.0;
                if dragged {
                    publish_primary(state, document, &mut effects);
                }
                Status::Handled
            }
            Event::Key(ref input) => match document {
                Some(document) => key(state, document, input, &mut effects),
                None => Status::Ignored,
            },
            _ => Status::Ignored,
        };
        self.finish(cx, effects, status)
    }

    fn focusable(&self) -> bool {
        true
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
