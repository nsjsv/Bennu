//! Tondo 画的分页文档（PDF、Office 转出来的 PDF）：和 iced 版（`document_preview_panel`）看的是同一份文档
//! （[`PagedDocumentPreview`]）。文档管排版（每页多高、在哪、要渲染哪几页）；这里管滚、画看得见的页、把滚到哪报上去
//! （文档按它决定渲染哪几页），文档自己跳了（翻页、缩放、跳到匹配）就跟着跳。
//!
//! 页是白纸（颜色不跟主题，和 iced 版一样），渲染好的页图按页的大小画上去；搜索匹配、当前那处、选中的字按页内比例画成
//! 半透明色块。按下、拖、双击换成页内比例交给文档（拖选、选词）；键盘：PageUp/PageDown/Home/End 翻页，+/-/0 缩放，
//! Ctrl+滚轮缩放，Ctrl+F 搜索、F3 下一处、Ctrl+C 复制。

use std::collections::HashMap;
use std::marker::PhantomData;
use std::time::Duration;

use bennu_localization::tr;
use tondo::{
    Axis, Color, FontWeight, Image, Key, KeyInput, Painter, PointerButton, Rect, TextLine,
};
use tondo_ui::glide::{Glide, WHEEL_STEP};
use tondo_ui::{
    newer, Animation, Change, Constraints, Element, Event, EventCx, Extent, LayoutCx, PaintCx,
    Status, Widget,
};

use crate::document_preview::{
    DocumentPageTurn, DocumentPageView, DocumentPreviewMessage, DocumentTextLayer,
    DocumentTextMessage, DocumentZoom, PageMarkKind, PageRect, PagedDocumentPreview,
};
use crate::engine::PreviewLoadSurface;
use crate::preview::{PreviewContent, PreviewSize, PreviewState};
use crate::preview_message::PreviewMessage;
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
        surface,
        host: PhantomData,
    }
}

pub(crate) struct DocumentView<H> {
    state: State,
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
    /// 缩到页的大小的页图：按页号记着原图和大小，原图和大小都没变就不重缩。
    scaled: HashMap<usize, (usize, u32, u32, Image)>,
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
    picture: Option<Image>,
    marks: Vec<(PageRect, PageMarkKind)>,
    /// 页图还没来：「正在渲染」「读不了」……居中一行灰字。
    note: Option<TextLine>,
}

fn active<H: PreviewHost>(host: &H) -> Option<&PagedDocumentPreview> {
    match &host.preview_engine().preview {
        Some(PreviewState::Ready(PreviewContent::PagedDocument(document))) => Some(document),
        _ => None,
    }
}

fn mark_color(kind: PageMarkKind) -> Color {
    // 和 iced 版一样：匹配黄、当前那处橙、选中蓝，都半透明，盖在字上还看得清字。纸是白的，颜色不跟主题走。
    match kind {
        PageMarkKind::Match => Color::rgba(1.0, 0.84, 0.0, 0.35),
        PageMarkKind::CurrentMatch => Color::rgba(1.0, 0.55, 0.0, 0.55),
        PageMarkKind::Selection => Color::rgba(0.16, 0.45, 0.95, 0.35),
    }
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
    fn sync(&mut self, document: &PagedDocumentPreview, own: Extent) {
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
        let max_x = (document.content_width() - own.width).max(0.0);
        let max_y = (document.content_height() - own.height).max(0.0);
        let (right, down) = std::mem::take(&mut self.pending);
        self.offset = (
            (self.offset.0 + right).clamp(0.0, max_x),
            (self.offset.1 + down).clamp(0.0, max_y),
        );
    }

    /// 和上次报的不一样就报：文档按它决定渲染哪几页、页码框显示第几页。
    fn queue_report(&mut self, document: &PagedDocumentPreview, own: Extent) {
        let key = document.viewport_key();
        let report = Report {
            offset: self.offset,
            viewport_height: own.height,
            layout_generation: key.layout_generation,
        };
        if self.reported == Some(report) || own.height <= 0.0 {
            return;
        }
        self.reported = Some(report);
        self.document(DocumentPreviewMessage::Scrolled {
            key,
            offset_x: self.offset.0,
            offset_y: self.offset.1,
            viewport_height: own.height,
            content_height: document.content_height(),
        });
    }

    fn place_pages<H: PreviewHost>(
        &mut self,
        cx: &mut LayoutCx<'_, H>,
        document: &PagedDocumentPreview,
        own: Extent,
    ) {
        let host = cx.app();
        let page_width = document.page_width();
        let left = (document.content_width() - page_width) / 2.0 - self.offset.0;
        let mut pages = Vec::new();
        let mut kept = HashMap::new();
        for &index in document.wanted_pages() {
            let Some(layout) = document.page_layout(index) else {
                continue;
            };
            let top = layout.top - self.offset.1;
            if top > own.height || top + layout.height < 0.0 {
                continue;
            }
            let (picture, note) = match document.page_view(index) {
                DocumentPageView::Ready(handle) => (host.picture(handle), None),
                DocumentPageView::Error(error) => (None, Some(error.to_owned())),
                DocumentPageView::Loading => (None, Some(tr!("Rendering page..."))),
                DocumentPageView::Deferred => {
                    (None, Some(tr!("Page deferred by preview memory limit")))
                }
            };
            let physical = (
                (page_width * self.scale).round().max(1.0) as u32,
                (layout.height * self.scale).round().max(1.0) as u32,
            );
            let picture = picture.map(|image| {
                let reuse = self.scaled.remove(&index).filter(|(identity, w, h, _)| {
                    (*identity, *w, *h) == (image.identity(), physical.0, physical.1)
                });
                let scaled = match reuse {
                    Some((_, _, _, scaled)) => scaled,
                    None if (image.width(), image.height()) == physical => image.clone(),
                    None => image.scaled(physical.0, physical.1),
                };
                kept.insert(
                    index,
                    (image.identity(), physical.0, physical.1, scaled.clone()),
                );
                scaled
            });
            let note_px = cx.font_px(NOTE_SIZE);
            let note = note.map(|line| cx.text().line(&line, note_px, FontWeight::Regular));
            pages.push(ShownPage {
                index,
                rect: (left, top, page_width, layout.height),
                picture,
                marks: document.page_marks(index),
                note,
            });
        }
        self.scaled = kept;
        self.pages = pages;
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

    fn frame(&self) -> tondo_ui::Frame {
        tondo_ui::Frame {
            width: tondo_ui::fill(),
            height: tondo_ui::fill(),
        }
    }

    fn layout(&mut self, cx: &mut LayoutCx<'_, H>, constraints: Constraints) -> Extent {
        let own = constraints.max;
        self.state.scale = cx.scale();
        let size = PreviewSize {
            width: own.width,
            height: own.height,
        };
        if self.state.size != Some(size) && own.width.is_finite() && own.height.is_finite() {
            self.state.size = Some(size);
            self.state.outbox.push(Outgoing::Sized(size));
        }
        let host = cx.app();
        match active(host) {
            Some(document) => {
                self.state.sync(document, own);
                self.state.place_pages(cx, document, own);
                self.state.queue_report(document, own);
            }
            None => {
                self.state.pages.clear();
                self.state.scaled.clear();
            }
        }
        if !self.state.outbox.is_empty() {
            cx.animate();
        }
        own
    }

    fn paint(&self, painter: &mut Painter, cx: &mut PaintCx<'_>) {
        let bounds = cx.bounds;
        let scale = cx.scale;
        let px = |logical: f32| (logical * scale).round() as i32;
        let palette = &cx.theme.palette;
        let mut painter = painter.clipped(bounds);
        for page in &self.state.pages {
            let (left, top, width, height) = page.rect;
            let paper = Rect::new(
                bounds.x + px(left),
                bounds.y + px(top),
                px(width).max(1),
                px(height).max(1),
            );
            // 细边：浅色界面里白纸和底色挨得近，描一圈看得出纸的边。
            painter.fill_rounded_rect(paper.inset(-1), cx.px(3.0), palette.outline);
            painter.fill_rounded_rect(paper, cx.px(3.0), PAPER);
            if let Some(picture) = &page.picture {
                painter.draw_image(picture, (paper.x, paper.y), paper, 0.0);
            } else if let Some(note) = &page.note {
                let x = paper.x + ((paper.width as f32 - note.width()) / 2.0).round() as i32;
                let y = paper.y + ((paper.height as f32 - note.height()) / 2.0).round() as i32;
                note.draw_fitted(&mut painter, cx.text, x, y, paper.width, palette.muted);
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
