//! Tondo 画的分页文档（PDF、Office 转出来的 PDF）。文档（[`PagedDocumentPreview`]）管排版（每页多高、在哪、要渲染哪几页）；这里管滚、画看得见的页、把滚到哪报上去
//! （文档按它决定渲染哪几页），文档自己跳了（翻页、缩放、跳到匹配）就跟着跳。
//!
//! 页是白纸（颜色不跟主题），渲染好的页图按页的大小画上去；搜索匹配、当前那处、选中的字按页内比例画成
//! 半透明色块；还没渲染好的先是一张白纸，图到了淡入，等久了才写「正在渲染」。右边一条滚动条，页比面板宽时下边也有一条。按下、拖、双击换成页内比例交给文档（拖选、选词）；键盘：PageUp/PageDown/Home/End 翻页，+/-/0 缩放，
//! Ctrl+滚轮缩放，Ctrl+F 搜索、F3 下一处、Ctrl+C 复制。

use std::marker::PhantomData;
use std::time::Duration;

use bennu_localization::tr;
use tondo::{
    Axis, Color, FontWeight, Key, KeyInput, Painter, PointerButton, Rect, Spring, SpringParams,
    TextLine,
};
use tondo_ui::glide::{Glide, WHEEL_STEP};
use tondo_ui::{
    newer, scroll_bar, Animation, Change, Children, Constraints, Element, Event, EventCx, Extent,
    LayoutCx, PaintCx, Resample, ScaledPicture, Status, Widget, SCROLL_GUTTER, WHOLE,
};

use crate::document_preview::{
    DocumentPageTurn, DocumentPageView, DocumentPreviewMessage, DocumentTextLayer,
    DocumentTextMessage, DocumentZoom, PageMarkKind, PageRect, PagedDocumentPreview,
};
use crate::engine::PreviewLoadSurface;
use crate::preview::{PreviewContent, PreviewSize, PreviewState};
use crate::preview_message::PreviewMessage;
use crate::preview_reveal::LOADING_HINT_DELAY;
use crate::scroll_bars::{place_scroll_bar, DraggedTo};
use crate::text_document::SearchDirection;
use crate::tondo_panel::PreviewHost;

/// 纸的颜色：总是白的，深色界面里也是（字是黑的）。
const PAPER: Color = Color::hex(0xFF_FF_FF);
/// 页上那行灰字的字号（逻辑像素）。
const NOTE_SIZE: f32 = 13.0;
/// 两下之间离得比这近（逻辑像素）才算连着点。
const MULTI_CLICK_DISTANCE: f64 = 6.0;
/// 两次报上去的位置差得比这少（逻辑像素）就算一样：文档按整像素夹，来回差一点不算它跳了。
const SAME_OFFSET: f32 = 0.5;

/// 停靠栏、预览窗口里的分页文档：占满给的地方。文档在宿主的预览状态里。
pub(crate) fn document_view<H: PreviewHost>(surface: PreviewLoadSurface) -> DocumentView<H> {
    DocumentView {
        state: State::default(),
        bars: Some(vec![
            scroll_bar(Axis::Vertical, 0.0, 1.0).into(),
            scroll_bar(Axis::Horizontal, 0.0, 1.0).into(),
        ]),
        surface,
        host: PhantomData,
    }
}

pub(crate) struct DocumentView<H: 'static> {
    state: State,
    /// 竖着、横着的滚动条：新建时交给框架，之后在排版时照滚到哪更新。
    bars: Option<Vec<Element<H>>>,
    /// 在停靠栏还是预览窗口里：排出来多大按它交给宿主。
    surface: PreviewLoadSurface,
    host: PhantomData<fn(&H)>,
}

#[derive(Default)]
struct State {
    /// 滚到哪（逻辑像素）：横、竖。
    offset: (f32, f32),
    /// 动画推出来、等排版时（拿得到文档）再滚的距离。
    pending: (f32, f32),
    vertical: Glide,
    horizontal: Glide,
    /// 竖着、横着的滚动条拖到了哪，排版时照着滚。
    thumb: DraggedTo,
    thumb_across: DraggedTo,
    /// 上次看到的文档位置：文档自己挪了（不是照着报上去的挪的）就跟着跳。
    seen: Option<(f32, f32)>,
    /// 上次报上去的：位置、视口高、文档的排版代号。
    reported: Option<Report>,
    /// 排版时量到的大小（逻辑像素）：变了要报给宿主，文档按它排页宽。
    size: Option<PreviewSize>,
    /// 要交给宿主的事（排版时定下，下一个事件里交）。
    outbox: Vec<Outgoing>,
    scale: f32,
    /// 看得见的页：在控件里的位置（逻辑像素，已经减掉滚动）、页图、标记、没图时那行字。
    pages: Vec<ShownPage>,
    /// 文字层好了：指针在页上是文字光标。
    text_ready: bool,
    /// 按着主键（在拖选）。
    pressed: bool,
    /// 上一下按在哪（窗口物理像素）、什么时候：连着的第二下是双击（选词）。
    last_press: Option<(std::time::Instant, f64, f64)>,
}

#[derive(Clone, Copy, PartialEq)]
struct Report {
    offset: (f32, f32),
    viewport_height: f32,
    layout_generation: u64,
}

enum Outgoing {
    Message(Box<PreviewMessage>),
    Sized(PreviewSize),
}

struct ShownPage {
    index: usize,
    /// 控件里的位置（逻辑像素）。
    rect: (f32, f32, f32, f32),
    /// 页图，缩好看得见的那一块；还没来时没有。
    picture: Option<ScaledPicture>,
    marks: Vec<(PageRect, PageMarkKind)>,
    /// 页图还没来：「正在渲染」「读不了」……居中一行灰字。
    note: Option<TextLine>,
    arrival: Arrival,
}

/// 一页来到了哪一步：先是白纸，等过 [`LOADING_HINT_DELAY`] 才淡入那行灰字（渲染得快就不闪字），图到了从白纸上淡入。
struct Arrival {
    /// 露出来以后等了多久（秒）。
    waited: f64,
    note: Spring,
    picture: Spring,
}

impl Arrival {
    /// 刚露出来的一页：图已经在的直接画，不淡入。
    fn new(picture_ready: bool) -> Self {
        let picture = if picture_ready { 1.0 } else { 0.0 };
        Self {
            waited: 0.0,
            note: Spring::new(0.0, SpringParams::FADE),
            picture: Spring::new(picture, SpringParams::FADE),
        }
    }

    fn follow(&mut self, picture_ready: bool) {
        match picture_ready {
            true => self.picture.set_target(1.0),
            // 渲染好的图因为内存上限收走了：回到白纸，重新等。
            false if self.picture.target() > 0.0 => *self = Self::new(false),
            false => {}
        }
    }

    fn waiting(&self) -> bool {
        self.picture.target() == 0.0 && self.waited < LOADING_HINT_DELAY.as_secs_f64()
    }

    fn moving(&self) -> bool {
        self.waiting() || !self.note.is_settled() || !self.picture.is_settled()
    }

    /// 走一步，看得出变化时返回真。
    fn step(&mut self, seconds: f64) -> bool {
        if self.waiting() {
            self.waited += seconds;
            if !self.waiting() {
                self.note.set_target(1.0);
            }
        }
        let before = (self.note.value(), self.picture.value());
        self.note.step(seconds);
        self.picture.step(seconds);
        before != (self.note.value(), self.picture.value())
    }
}

fn active<H: PreviewHost>(host: &H) -> Option<&PagedDocumentPreview> {
    match &host.preview_engine().preview {
        Some(PreviewState::Ready(PreviewContent::PagedDocument(document))) => Some(document),
        _ => None,
    }
}

fn mark_color(kind: PageMarkKind) -> Color {
    // 匹配黄、当前那处橙、选中蓝，都半透明，盖在字上还看得清字。纸是白的，颜色不跟主题走。
    match kind {
        PageMarkKind::Match => Color::rgba(1.0, 0.84, 0.0, 0.35),
        PageMarkKind::CurrentMatch => Color::rgba(1.0, 0.55, 0.0, 0.55),
        PageMarkKind::Selection => Color::rgba(0.16, 0.45, 0.95, 0.35),
    }
}

/// 控件里的一块（逻辑像素）按整物理像素画在哪。
fn physical((left, top, width, height): (f32, f32, f32, f32), scale: f32) -> Rect {
    let px = |logical: f32| (logical * scale).round() as i32;
    Rect::new(px(left), px(top), px(width).max(1), px(height).max(1))
}

impl State {
    fn text(&mut self, message: DocumentTextMessage) {
        self.document(DocumentPreviewMessage::Text(message));
    }

    fn document(&mut self, message: DocumentPreviewMessage) {
        self.outbox.push(Outgoing::Message(Box::new(
            PreviewMessage::DocumentPreview(message),
        )));
    }

    /// 控件里的一点（逻辑像素）落在第几页的哪（页内比例）。
    fn page_at(&self, x: f32, y: f32) -> Option<(usize, f32, f32)> {
        self.pages.iter().find_map(|page| {
            let (left, top, width, height) = page.rect;
            let inside = x >= left && x < left + width && y >= top && y < top + height;
            inside.then(|| (page.index, (x - left) / width, (y - top) / height))
        })
    }

    /// 拖选时指针到了页外：夹到离它最近的那页的边上，选区照样跟着。
    fn nearest_page(&self, x: f32, y: f32) -> Option<(usize, f32, f32)> {
        let distance = |page: &ShownPage| {
            let (_, top, _, height) = page.rect;
            if y < top {
                top - y
            } else if y > top + height {
                y - top - height
            } else {
                0.0
            }
        };
        let page = self
            .pages
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        let (left, top, width, height) = page.rect;
        Some((
            page.index,
            ((x - left) / width).clamp(0.0, 1.0),
            ((y - top) / height).clamp(0.0, 1.0),
        ))
    }

    /// 文档自己挪了就跟过去；再加上滚轮、触控板推出来的，夹在文档的范围里。
    fn sync(&mut self, document: &PagedDocumentPreview, room: Extent) {
        let model = (document.horizontal_offset(), document.viewport_offset());
        let echo = self.reported.is_some_and(|reported| {
            (reported.offset.0 - model.0).abs() < SAME_OFFSET
                && (reported.offset.1 - model.1).abs() < SAME_OFFSET
        });
        let moved = self.seen.is_none_or(|seen| {
            (seen.0 - model.0).abs() >= SAME_OFFSET || (seen.1 - model.1).abs() >= SAME_OFFSET
        });
        if moved && !echo {
            // 翻页、缩放、跳到匹配：文档先定了位置，滚动区跟着。挪了一半的滚动也停下。
            self.offset = model;
            self.pending = (0.0, 0.0);
            self.vertical.stop();
            self.horizontal.stop();
        }
        self.seen = Some(model);
        let max_x = (document.content_width() - room.width).max(0.0);
        let max_y = (document.content_height() - room.height).max(0.0);
        if let Some(fraction) = self.thumb.take() {
            self.offset.1 = (fraction * f64::from(max_y)) as f32;
            self.vertical.stop();
        }
        if let Some(fraction) = self.thumb_across.take() {
            self.offset.0 = (fraction * f64::from(max_x)) as f32;
            self.horizontal.stop();
        }
        let (right, down) = std::mem::take(&mut self.pending);
        self.offset = (
            (self.offset.0 + right).clamp(0.0, max_x),
            (self.offset.1 + down).clamp(0.0, max_y),
        );
    }

    /// 和上次报的不一样就报：文档按它决定渲染哪几页、页码框显示第几页。
    fn queue_report(&mut self, document: &PagedDocumentPreview, room: Extent) {
        let key = document.viewport_key();
        let report = Report {
            offset: self.offset,
            viewport_height: room.height,
            layout_generation: key.layout_generation,
        };
        if self.reported == Some(report) || room.height <= 0.0 {
            return;
        }
        self.reported = Some(report);
        self.document(DocumentPreviewMessage::Scrolled {
            key,
            offset_x: self.offset.0,
            offset_y: self.offset.1,
            viewport_height: room.height,
            content_height: document.content_height(),
        });
    }

    fn place_pages<H: PreviewHost>(
        &mut self,
        cx: &mut LayoutCx<'_, H>,
        document: &PagedDocumentPreview,
        room: Extent,
    ) {
        let host = cx.app();
        let page_width = document.page_width();
        let left = (document.content_width() - page_width) / 2.0 - self.offset.0;
        let window = physical((0.0, 0.0, room.width, room.height), self.scale);
        let mut before = std::mem::take(&mut self.pages);
        for &index in document.wanted_pages() {
            let Some(layout) = document.page_layout(index) else {
                continue;
            };
            let rect = (left, layout.top - self.offset.1, page_width, layout.height);
            let paper = physical(rect, self.scale);
            if !paper.intersects(window) {
                continue;
            }
            let (image, note) = match document.page_view(index) {
                DocumentPageView::Ready(handle) => (host.picture(handle), None),
                DocumentPageView::Error(error) => (None, Some(error.to_owned())),
                DocumentPageView::Loading => (None, Some(tr!("Rendering page..."))),
                DocumentPageView::Deferred => {
                    (None, Some(tr!("Page deferred by preview memory limit")))
                }
            };
            let (mut arrival, scaled) = before
                .iter()
                .position(|page| page.index == index)
                .map(|at| before.swap_remove(at))
                .map_or_else(
                    || (Arrival::new(image.is_some()), None),
                    |page| (page.arrival, page.picture),
                );
            arrival.follow(image.is_some());
            if arrival.moving() {
                cx.animate();
            }
            let picture = image.map(|image| {
                let mut scaled = scaled.unwrap_or_default();
                scaled.show(
                    &[(&image, WHOLE)],
                    (paper.width, paper.height),
                    Resample::Smooth,
                    paper.intersect(window).translate(-paper.x, -paper.y),
                );
                scaled
            });
            let note_px = cx.font_px(NOTE_SIZE);
            let note = note.map(|line| cx.text().line(&line, note_px, FontWeight::Regular));
            self.pages.push(ShownPage {
                index,
                rect,
                picture,
                marks: document.page_marks(index),
                note,
                arrival,
            });
        }
        self.text_ready = matches!(document.text_layer(), DocumentTextLayer::Ready(_));
    }

    fn key(&mut self, input: &KeyInput, search_open: bool) -> Status {
        let modifiers = input.modifiers;
        if modifiers.alt || modifiers.logo {
            return Status::Ignored;
        }
        let text = input.text.as_deref().map(str::to_ascii_lowercase);
        match (input.key, text.as_deref()) {
            (_, Some("f")) if modifiers.ctrl => self.text(DocumentTextMessage::SearchOpened),
            (_, Some("c")) if modifiers.ctrl => self.text(DocumentTextMessage::CopyRequested),
            (Key::Function(3), _) => self.text(DocumentTextMessage::Stepped(if modifiers.shift {
                SearchDirection::Backward
            } else {
                SearchDirection::Forward
            })),
            (Key::Escape, _) if search_open => self.text(DocumentTextMessage::SearchClosed),
            (Key::PageDown, _) => {
                self.document(DocumentPreviewMessage::PageTurned(DocumentPageTurn::Next))
            }
            (Key::PageUp, _) => self.document(DocumentPreviewMessage::PageTurned(
                DocumentPageTurn::Previous,
            )),
            (Key::Home, _) => {
                self.document(DocumentPreviewMessage::PageTurned(DocumentPageTurn::First))
            }
            (Key::End, _) => {
                self.document(DocumentPreviewMessage::PageTurned(DocumentPageTurn::Last))
            }
            (_, Some("+" | "=")) => self.document(DocumentPreviewMessage::Zoomed(DocumentZoom::In)),
            (_, Some("-")) => self.document(DocumentPreviewMessage::Zoomed(DocumentZoom::Out)),
            (_, Some("0")) => self.document(DocumentPreviewMessage::Zoomed(DocumentZoom::FitWidth)),
            (Key::Up | Key::Down, _) => {
                let line = WHEEL_STEP as f32 / 2.0;
                self.pending.1 += if input.key == Key::Up { -line } else { line };
            }
            _ => return Status::Ignored,
        }
        Status::Handled
    }
}

impl<H: PreviewHost> DocumentView<H> {
    /// 右边、下边的滚动条：滑块照滚到哪、看得见几成摆，拖到哪记下来，排版时照着滚。
    fn place_bars(
        &self,
        cx: &mut LayoutCx<'_, H>,
        document: &PagedDocumentPreview,
        room: Extent,
        own: Extent,
    ) {
        let [down, across] = cx.children()[..] else {
            unreachable!("两条滚动条");
        };
        // 面板拉窄的那一刻，文档还是照原来的宽排的，要等它重排：那不算页比面板宽，横条不闪出来。
        let wider = document.centered_horizontal_offset() * 2.0 >= SAME_OFFSET;
        let content_width = if wider {
            document.content_width()
        } else {
            room.width
        };
        let reach = |offset: f32, content: f32, room: f32| {
            let hidden = content - room;
            match hidden > 0.0 {
                true => ((offset / hidden).into(), (room / content).into()),
                false => (0.0, 1.0),
            }
        };
        let (width, height) = (own.width.round() as i32, own.height.round() as i32);
        let bar = cx.px(SCROLL_GUTTER).round() as i32;
        let state = &self.state;
        place_scroll_bar(
            cx,
            down,
            Axis::Vertical,
            reach(state.offset.1, document.content_height(), room.height),
            &state.thumb,
            Rect::from_edges(width - bar, 0, width, height),
        );
        place_scroll_bar(
            cx,
            across,
            Axis::Horizontal,
            reach(state.offset.0, content_width, room.width),
            &state.thumb_across,
            Rect::from_edges(0, height - bar, (width - bar).max(0), height),
        );
    }

    /// 排版时定下要交的事，在事件里交（排版时改不了应用）。
    fn flush(&mut self, cx: &mut EventCx<'_, H>) {
        if self.state.outbox.is_empty() {
            return;
        }
        let outgoing = std::mem::take(&mut self.state.outbox);
        let surface = self.surface;
        cx.update(move |host| {
            for item in outgoing {
                match item {
                    Outgoing::Message(message) => host.dispatch_preview(*message),
                    Outgoing::Sized(size) => host.preview_panel_sized(surface, size),
                }
            }
        });
    }
}

impl<H: PreviewHost> Widget<H> for DocumentView<H> {
    fn merge(&mut self, newer_widget: Box<dyn Widget<H>>) -> Change {
        let incoming: DocumentView<H> = newer(newer_widget);
        self.surface = incoming.surface;
        // 文档在应用里：每次重新描述都可能来了页图、换了标记、跳了，排一次版对一对。
        Change::LAYOUT | Change::PAINT
    }

    fn children(&mut self, _app: &H) -> Children<H> {
        match self.bars.take() {
            Some(bars) => Children::New(bars),
            None => Children::Keep,
        }
    }

    fn frame(&self) -> tondo_ui::Frame {
        tondo_ui::Frame {
            width: tondo_ui::fill(),
            height: tondo_ui::fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, H>, constraints: Constraints) -> Extent {
        let own = constraints.max;
        let scale = cx.scale();
        self.state.scale = scale;
        // 文档的排版（页宽、滚到哪）都是逻辑像素。
        let room = Extent::new(own.width / scale, own.height / scale);
        let size = PreviewSize {
            width: room.width,
            height: room.height,
        };
        if self.state.size != Some(size) && own.width.is_finite() && own.height.is_finite() {
            self.state.size = Some(size);
            self.state.outbox.push(Outgoing::Sized(size));
        }
        let host = cx.app();
        match active(host) {
            Some(document) => {
                self.state.sync(document, room);
                self.state.place_pages(cx, document, room);
                self.state.queue_report(document, room);
                self.place_bars(cx, document, room, own);
            }
            None => {
                self.state.pages.clear();
            }
        }
        if !self.state.outbox.is_empty() {
            cx.animate();
        }
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let bounds = cx.bounds;
        let palette = &cx.theme.palette;
        let mut painter = painter.clipped(bounds);
        for page in &self.state.pages {
            let paper = physical(page.rect, cx.scale).translate(bounds.x, bounds.y);
            // 细边：浅色界面里白纸和底色挨得近，描一圈看得出纸的边。
            painter.fill_rounded_rect(paper.inset(-1), cx.px(3.0), palette.outline);
            painter.fill_rounded_rect(paper, cx.px(3.0), PAPER);
            if let Some(picture) = &page.picture {
                picture.paint(&mut painter.clipped(paper), (paper.x, paper.y));
                // 纸是白的，图上盖一层越来越淡的白就是从白纸上淡入。
                let veil = 1.0 - page.arrival.picture.value() as f32;
                if veil > 0.0 {
                    painter.fill_rect(paper, PAPER.with_alpha(veil));
                }
            } else if let Some(note) = &page.note {
                let muted = palette.muted;
                let ink = muted.with_alpha(muted.a * page.arrival.note.value() as f32);
                let x = paper.x + ((paper.width as f32 - note.width()) / 2.0).round() as i32;
                let y = paper.y + ((paper.height as f32 - note.height()) / 2.0).round() as i32;
                note.draw_fitted(&mut painter, cx.text, x, y, paper.width, ink);
            }
            for (mark, kind) in &page.marks {
                let rect = Rect::from_edges(
                    paper.x + (mark.left * paper.width as f32).round() as i32,
                    paper.y + (mark.top * paper.height as f32).round() as i32,
                    paper.x + (mark.right * paper.width as f32).round() as i32,
                    paper.y + (mark.bottom * paper.height as f32).round() as i32,
                );
                painter.fill_rect(rect, mark_color(*kind));
            }
        }
    }

    fn animate(&mut self, seconds: f64) -> Animation {
        let state = &mut self.state;
        let down = state.vertical.step(seconds) as f32;
        let right = state.horizontal.step(seconds) as f32;
        state.pending.0 += right;
        state.pending.1 += down;
        let moved = down != 0.0 || right != 0.0;
        let mut fading = false;
        for page in &mut state.pages {
            fading |= page.arrival.step(seconds);
        }
        Animation {
            change: match (moved, fading) {
                (true, _) => Change::LAYOUT | Change::PAINT,
                (false, true) => Change::PAINT,
                (false, false) => Change::NONE,
            },
            running: state.vertical.moving()
                || state.horizontal.moving()
                || state.pages.iter().any(|page| page.arrival.moving()),
            wake: (!state.outbox.is_empty()).then_some(Duration::ZERO),
            ..Animation::IDLE
        }
    }

    fn event(&mut self, event: &Event, cx: &mut EventCx<'_, H>) -> Status {
        let (bounds, scale, now, modifiers) = (cx.bounds(), cx.scale(), cx.now(), cx.modifiers());
        let double_click = cx.double_click();
        let local = |x: f64, y: f64| {
            (
                ((x - f64::from(bounds.x)) / f64::from(scale)) as f32,
                ((y - f64::from(bounds.y)) / f64::from(scale)) as f32,
            )
        };
        let (search_open, selecting) = active(cx.app()).map_or((false, false), |document| {
            (document.search().is_some(), document.is_selecting())
        });
        let state = &mut self.state;
        let status = match *event {
            Event::Scroll { axis, delta, .. } if modifiers.ctrl => {
                let upward = matches!(
                    delta,
                    tondo::ScrollDelta::Steps(steps) | tondo::ScrollDelta::Pixels(steps)
                        if steps < 0.0
                );
                if axis == Axis::Vertical && delta != tondo::ScrollDelta::Released {
                    state.document(DocumentPreviewMessage::Zoomed(if upward {
                        DocumentZoom::In
                    } else {
                        DocumentZoom::Out
                    }));
                }
                Status::Handled
            }
            Event::Scroll { axis, delta, .. } => {
                let glide = match axis {
                    Axis::Vertical => &mut state.vertical,
                    Axis::Horizontal => &mut state.horizontal,
                };
                glide.wheel(delta, WHEEL_STEP, scale, now);
                cx.invalidate(Change::ANIMATE);
                Status::Handled
            }
            Event::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                cx.request_focus();
                let near = f64::from(scale) * MULTI_CLICK_DISTANCE;
                let second = state.last_press.is_some_and(|(at, last_x, last_y)| {
                    now.saturating_duration_since(at) <= double_click
                        && (x - last_x).abs() <= near
                        && (y - last_y).abs() <= near
                });
                // 第三下重新从一下数起（文档只认按下和双击）。
                state.last_press = (!second).then_some((now, x, y));
                let (x, y) = local(x, y);
                if let Some((page, x, y)) = state.page_at(x, y) {
                    cx.capture_pointer();
                    state.pressed = true;
                    if second {
                        state.text(DocumentTextMessage::DoubleClicked { page, x, y });
                    } else {
                        state.text(DocumentTextMessage::Pressed { page, x, y });
                    }
                }
                Status::Handled
            }
            Event::PointerMoved { x, y } if state.pressed && selecting => {
                let (x, y) = local(x, y);
                if let Some((page, x, y)) = state.nearest_page(x, y) {
                    state.text(DocumentTextMessage::PointerMoved { page, x, y });
                }
                Status::Handled
            }
            Event::PointerReleased {
                button: PointerButton::Primary,
                ..
            } if state.pressed => {
                state.pressed = false;
                state.text(DocumentTextMessage::Released);
                Status::Handled
            }
            Event::Key(ref input) => state.key(input, search_open),
            _ => Status::Ignored,
        };
        if self.state.pending != (0.0, 0.0) {
            cx.invalidate(Change::LAYOUT | Change::PAINT);
        }
        self.flush(cx);
        status
    }

    fn focusable(&self) -> bool {
        true
    }

    fn pointer_shape(&self) -> tondo_ui::PointerShape {
        match self.state.text_ready {
            true => tondo_ui::PointerShape::Text,
            false => tondo_ui::PointerShape::Default,
        }
    }
}

impl<H: PreviewHost> From<DocumentView<H>> for Element<H> {
    fn from(view: DocumentView<H>) -> Self {
        Element::new(view)
    }
}

#[cfg(test)]
#[path = "tondo_document_view_tests.rs"]
mod tests;
