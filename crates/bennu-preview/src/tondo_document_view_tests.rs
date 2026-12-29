//! Tondo 画的分页文档（[`super::document_view`]）：画出看得见的页，滚轮滚、把滚到哪报给文档，文档自己跳了跟着跳；
//! 按在页上交页内比例。宿主像引擎那样把报上去的位置、翻页交给文档。不连显示服务器，画到不再动。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use tokio_util::sync::CancellationToken;
use tondo::{
    Application, Canvas, Damage, FrameContext, InputEvent, KeyInput, Modifiers, PointerButton,
    ScrollDelta, Size, WindowRequests,
};
use tondo_ui::readable::check_readable;
use tondo_ui::{space, App, Element, Runtime, TextInput, WindowId, MAIN_WINDOW};

use super::document_view;
use crate::document_preview::{
    DocumentPageRenderOutcome, DocumentPageRenderResult, DocumentPageSize, DocumentPageTurn,
    DocumentPreviewMessage, DocumentPreviewRequestKey, DocumentPreviewWorkspace,
    DocumentTextMessage, DocumentZoom, PageFit, PagedDocumentPreview, PreparedDocumentPreview,
};
use crate::engine::test_support::test_engine;
use crate::engine::{PreviewEngine, PreviewLoadSurface};
use crate::entry_icons::EntryIcon;
use crate::preview::{PreviewContent, PreviewSize, PreviewState};
use crate::preview_message::PreviewMessage;
use crate::text_view::TextViewSettings;
use crate::tondo_panel::{window_preview, PreviewHost};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 400;
const RED: [u8; 4] = [255, 0, 0, 255];

struct Host {
    engine: PreviewEngine,
    sent: Vec<PreviewMessage>,
    sized: Option<PreviewSize>,
}

impl Host {
    fn document(&mut self) -> &mut PagedDocumentPreview {
        self.engine.active_document_preview_mut().expect("开着文档")
    }

    fn shown(&self) -> &PagedDocumentPreview {
        super::active(self).expect("开着文档")
    }
}

impl PreviewHost for Host {
    fn preview_engine(&self) -> &PreviewEngine {
        &self.engine
    }

    /// 像引擎那样：滚到哪交给文档，翻页让文档跳。
    fn dispatch_preview(&mut self, message: PreviewMessage) {
        match &message {
            PreviewMessage::DocumentPreview(DocumentPreviewMessage::Scrolled {
                key,
                offset_x,
                offset_y,
                viewport_height,
                content_height,
            }) => {
                drop(self.engine.handle_document_preview_scrolled(
                    key.clone(),
                    *offset_x,
                    *offset_y,
                    *viewport_height,
                    *content_height,
                ));
            }
            PreviewMessage::DocumentPreview(DocumentPreviewMessage::Zoomed(zoom)) => {
                drop(self.engine.zoom_document_preview(*zoom));
            }
            PreviewMessage::DocumentPreview(DocumentPreviewMessage::PageTurned(turn)) => {
                let document = self.document();
                let page = document.page_after_turn(*turn);
                document.scroll_to_page(page);
            }
            PreviewMessage::DocumentPreview(DocumentPreviewMessage::PageNumberEdited(draft)) => {
                drop(self.engine.edit_document_page_number(draft.clone()));
            }
            PreviewMessage::DocumentPreview(DocumentPreviewMessage::PageNumberSubmitted) => {
                drop(self.engine.submit_document_page_number());
            }
            PreviewMessage::DocumentPreview(DocumentPreviewMessage::PageNumberAbandoned) => {
                drop(self.engine.abandon_document_page_number());
            }
            _ => {}
        }
        // 引擎随后排渲染：这里马上就渲染好。
        if let Some(document) = self.engine.active_document_preview_mut() {
            render_wanted(document);
        }
        self.sent.push(message);
    }

    fn file_icon_style(&self) -> FileIconStyle {
        FileIconStyle::Colored
    }

    fn entry_icon(&self, _icon: EntryIcon, side: f32) -> Element<Self> {
        space(side, side).into()
    }

    fn symbol(&self, _symbol: IconSymbol) -> tondo_ui::Icon {
        tondo_ui::Icon::Close
    }

    fn thumbnail(&self, _handle: &bennu_ui_types::image::Handle) -> Option<tondo_ui::Image> {
        unreachable!("页图都是解好的")
    }

    fn preview_panel_sized(&mut self, _surface: PreviewLoadSurface, size: PreviewSize) {
        self.sized = Some(size);
        if let Some(document) = self.engine.active_document_preview_mut() {
            document.resize(size, PageFit::Width).expect("排得下");
            render_wanted(document);
        }
    }

    fn text_view(&self) -> TextViewSettings {
        TextViewSettings::default()
    }
}

impl App for Host {
    fn view(&self, _window: WindowId) -> Element<Self> {
        match self.engine.preview_load_surface {
            PreviewLoadSurface::MainWindow => document_view(PreviewLoadSurface::MainWindow).into(),
            PreviewLoadSurface::StandaloneWindow => window_preview(self),
        }
    }
}

/// 十页 A4 竖着的文档，排在 `WIDTH` 宽的面板里；要渲染的页都已经渲染好了。
fn ten_pages() -> PagedDocumentPreview {
    let mut document = ten_blank_pages();
    render_wanted(&mut document);
    document
}

fn ten_blank_pages() -> PagedDocumentPreview {
    let path = PathBuf::from("/data/report.pdf");
    let page = DocumentPageSize::from_crop_box(595.0, 842.0, 0).expect("A4");
    PagedDocumentPreview::new(
        PreparedDocumentPreview {
            key: DocumentPreviewRequestKey {
                source_path: path.clone(),
                document_generation: 1,
            },
            workspace: Arc::new(DocumentPreviewWorkspace::for_pdf(path)),
            pages: vec![page; 10],
        },
        CancellationToken::new(),
        PreviewSize {
            width: WIDTH as f32,
            height: HEIGHT as f32,
        },
        PageFit::Width,
        1.0,
    )
    .expect("十页")
}

fn render_wanted(document: &mut PagedDocumentPreview) {
    for request in document.drain_render_requests(16) {
        let result = DocumentPageRenderResult {
            key: request.key.clone(),
            handle: crate::picture::Picture::from_rgba(1, 1, RED.to_vec()),
            width: request.plan.width,
            height: request.plan.height,
            rgba_bytes: 4,
        };
        document.accept_page_outcome(DocumentPageRenderOutcome::Ready(result));
    }
}

struct Viewer {
    runtime: Runtime<Host>,
    canvas: Canvas,
    now: Instant,
}

impl Viewer {
    fn new() -> Self {
        Self::on(PreviewLoadSurface::MainWindow)
    }

    fn on(surface: PreviewLoadSurface) -> Self {
        let mut viewer = Self::reading(surface, ten_pages(), 1.0);
        viewer.settle();
        viewer
    }

    fn reading(surface: PreviewLoadSurface, document: PagedDocumentPreview, scale: f64) -> Self {
        let mut engine = test_engine(surface);
        engine.preview_shown_path = Some(PathBuf::from("/data/report.pdf"));
        engine.preview = Some(PreviewState::Ready(PreviewContent::PagedDocument(
            Box::new(document),
        )));
        let mut runtime = Runtime::new(Host {
            engine,
            sent: Vec::new(),
            sized: None,
        });
        runtime.configure(
            MAIN_WINDOW,
            Size {
                width: WIDTH,
                height: HEIGHT,
            },
            scale,
        );
        Self {
            runtime,
            canvas: Canvas::new(WIDTH, HEIGHT),
            now: Instant::now(),
        }
    }

    fn frame(&mut self) {
        self.runtime.paint(
            MAIN_WINDOW,
            FrameContext {
                now: self.now,
                previous_frame: Duration::ZERO,
            },
            &mut self.canvas,
            &mut Damage::default(),
        );
        check_readable(self.runtime.accessibility_tree(MAIN_WINDOW));
        self.now += Duration::from_micros(16_667);
    }

    fn settle(&mut self) {
        self.settle_until(|_| false);
    }

    /// 画到 `seen`，或者不再动。
    fn settle_until(&mut self, seen: impl Fn(&Self) -> bool) {
        for _ in 0..600 {
            self.frame();
            if seen(self) {
                return;
            }
            if !self.runtime.wants_frame(MAIN_WINDOW) {
                match self.runtime.next_wakeup(MAIN_WINDOW) {
                    Some(at) => self.now = self.now.max(at),
                    None => return,
                }
            }
        }
        panic!("一直在要帧");
    }

    fn send(&mut self, event: InputEvent) {
        self.runtime
            .input(MAIN_WINDOW, event, &mut WindowRequests::default());
        self.settle();
    }

    fn key(&mut self, key: tondo::Key, text: Option<&str>, modifiers: Modifiers) {
        self.send(InputEvent::Key(KeyInput {
            key,
            text: text.map(str::to_owned),
            modifiers,
        }));
    }

    fn press(&mut self, x: f64, y: f64) {
        self.send(InputEvent::PointerMoved { x, y });
        self.send(InputEvent::PointerPressed {
            x,
            y,
            button: PointerButton::Primary,
        });
        self.send(InputEvent::PointerReleased {
            x,
            y,
            button: PointerButton::Primary,
        });
    }

    /// 页（红的）在第 `x` 列上占的像素行：一段段的上沿、下沿（含）。
    fn red_runs(&self, x: u32) -> Vec<(u32, u32)> {
        let mut runs = Vec::new();
        let mut start = None;
        for y in 0..HEIGHT {
            let red = self.canvas.rgba_at(x, y) == RED;
            match (red, start) {
                (true, None) => start = Some(y),
                (false, Some(top)) => {
                    runs.push((top, y - 1));
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(top) = start {
            runs.push((top, HEIGHT - 1));
        }
        runs
    }

    fn offset(&self) -> f32 {
        self.runtime
            .app()
            .engine
            .preview
            .as_ref()
            .and_then(|preview| match preview {
                PreviewState::Ready(PreviewContent::PagedDocument(document)) => {
                    Some(document.viewport_offset())
                }
                _ => None,
            })
            .expect("开着文档")
    }

    fn page_top(&self, page: usize) -> f32 {
        match &self.runtime.app().engine.preview {
            Some(PreviewState::Ready(PreviewContent::PagedDocument(document))) => {
                document.page_layout(page).expect("有这页").top
            }
            _ => panic!("开着文档"),
        }
    }
}

#[test]
fn the_first_pages_are_drawn_on_paper_and_the_size_is_reported() {
    let viewer = Viewer::new();
    assert_eq!(
        viewer.runtime.app().sized,
        Some(PreviewSize {
            width: WIDTH as f32,
            height: HEIGHT as f32
        })
    );
    let middle = WIDTH / 2;
    let runs = viewer.red_runs(middle);
    assert!(!runs.is_empty(), "第一页画出来了");
    assert!(runs[0].0 <= 2, "第一页贴着顶：{runs:?}");
    // 页宽是面板宽减去两边的留白（12），左右各留着。
    assert_ne!(viewer.canvas.rgba_at(4, runs[0].0 + 4), RED, "左边留白");
    assert_eq!(
        viewer.canvas.rgba_at(16, runs[0].0 + 4),
        RED,
        "页从留白后开始"
    );
    assert_ne!(
        viewer.canvas.rgba_at(WIDTH - 4, runs[0].0 + 4),
        RED,
        "右边留白"
    );
}

#[test]
fn the_wheel_scrolls_and_reports_where_it_is() {
    let mut viewer = Viewer::new();
    let before = viewer.red_runs(WIDTH / 2);
    viewer.send(InputEvent::Scroll {
        x: 160.0,
        y: 200.0,
        delta: ScrollDelta::Steps(3.0),
        axis: tondo::Axis::Vertical,
    });
    assert!(
        viewer.offset() > 100.0,
        "文档收到了新位置：{}",
        viewer.offset()
    );
    assert_ne!(viewer.red_runs(WIDTH / 2), before, "页跟着挪了");
}

#[test]
fn page_down_follows_the_document_to_the_next_page() {
    let mut viewer = Viewer::new();
    viewer.press(160.0, 100.0);
    viewer.key(tondo::Key::PageDown, None, Modifiers::default());
    let second = viewer.page_top(1);
    assert!((viewer.offset() - second).abs() < 0.5, "文档跳到第二页页头");
    // 滚动区跟着跳：第二页的页头贴着顶。
    let runs = viewer.red_runs(WIDTH / 2);
    assert!(
        runs.first().is_some_and(|run| run.0 <= 2),
        "第二页在顶上：{runs:?}"
    );
    assert!(matches!(
        viewer.runtime.app().sent.iter().find(|message| matches!(
            message,
            PreviewMessage::DocumentPreview(DocumentPreviewMessage::PageTurned(_))
        )),
        Some(PreviewMessage::DocumentPreview(
            DocumentPreviewMessage::PageTurned(DocumentPageTurn::Next)
        ))
    ));
}

#[test]
fn a_press_on_a_page_reports_where_on_the_page_and_ctrl_wheel_zooms() {
    let mut viewer = Viewer::new();
    viewer.press(160.0, 100.0);
    let pressed = viewer
        .runtime
        .app()
        .sent
        .iter()
        .find_map(|message| match message {
            PreviewMessage::DocumentPreview(DocumentPreviewMessage::Text(
                DocumentTextMessage::Pressed { page, x, y },
            )) => Some((*page, *x, *y)),
            _ => None,
        });
    let (page, x, y) = pressed.expect("按下交给了文档");
    assert_eq!(page, 0);
    assert!((x - 0.5).abs() < 0.02, "横着在页中间：{x}");
    assert!(y > 0.0 && y < 0.5, "竖着在页的上半：{y}");
    viewer.send(InputEvent::Scroll {
        x: 160.0,
        y: 200.0,
        delta: ScrollDelta::Steps(-1.0),
        axis: tondo::Axis::Vertical,
    });
    // Ctrl 是按着的：先按下 Ctrl。
    viewer.send(InputEvent::Modifiers(Modifiers {
        ctrl: true,
        ..Modifiers::default()
    }));
    viewer.send(InputEvent::Scroll {
        x: 160.0,
        y: 200.0,
        delta: ScrollDelta::Steps(-1.0),
        axis: tondo::Axis::Vertical,
    });
    assert!(viewer.runtime.app().sent.iter().any(|message| matches!(
        message,
        PreviewMessage::DocumentPreview(DocumentPreviewMessage::Zoomed(DocumentZoom::In))
    )));
}

/// 预览窗口底下那条：打页码、回车跳过去；打了一半点别处就回到看着的那页。
#[test]
fn a_typed_page_number_jumps_there_and_an_unfinished_one_is_forgotten() {
    let mut viewer = Viewer::on(PreviewLoadSurface::StandaloneWindow);
    let field = viewer.runtime.bounds_of::<TextInput<Host>>(MAIN_WINDOW)[0];
    let (x, y) = (
        f64::from(field.x + field.width / 2),
        f64::from(field.y + field.height / 2),
    );
    viewer.press(x, y);
    viewer.key(tondo::Key::Other, Some("7"), Modifiers::default());
    viewer.key(tondo::Key::Enter, None, Modifiers::default());
    assert_eq!(viewer.runtime.app().shown().current_page(), 6);

    viewer.key(tondo::Key::Other, Some("2"), Modifiers::default());
    // 点到页上：框里那个 2 不算数。
    viewer.press(f64::from(WIDTH) / 2.0, 60.0);
    let document = viewer.runtime.app().shown();
    assert_eq!(document.page_number_text(), "7");
    assert_eq!(document.current_page(), 6);
}

#[test]
fn zooming_leaves_the_buttons_of_the_page_bar_under_the_pointer() {
    let mut viewer = Viewer::on(PreviewLoadSurface::StandaloneWindow);
    let before = viewer.runtime.bounds_of::<TextInput<Host>>(MAIN_WINDOW);
    viewer.press(f64::from(WIDTH) / 2.0, 60.0);
    viewer.key(tondo::Key::Other, Some("+"), Modifiers::default());
    assert!(viewer.runtime.app().shown().zoom() > 1.0);
    assert_eq!(
        viewer.runtime.bounds_of::<TextInput<Host>>(MAIN_WINDOW),
        before
    );
}

#[test]
fn pages_fit_the_panel_at_any_screen_scale() {
    let mut viewer = Viewer::reading(PreviewLoadSurface::MainWindow, ten_pages(), 1.25);
    viewer.settle();
    let y = viewer.red_runs(WIDTH / 2)[0].0 + 4;
    assert_ne!(viewer.canvas.rgba_at(WIDTH - 5, y), RED, "右边留白");
    assert_eq!(
        viewer.canvas.rgba_at(WIDTH - 20, y),
        RED,
        "页铺到右边留白前"
    );
}

#[test]
fn dragging_the_scroll_bar_scrolls_the_document() {
    let mut viewer = Viewer::new();
    // 滚动条贴着右边，滑块在最上面。
    let x = f64::from(WIDTH) - 7.0;
    viewer.send(InputEvent::PointerMoved { x, y: 10.0 });
    viewer.send(InputEvent::PointerPressed {
        x,
        y: 10.0,
        button: PointerButton::Primary,
    });
    let y = f64::from(HEIGHT) + 200.0;
    viewer.send(InputEvent::PointerMoved { x, y });
    viewer.send(InputEvent::PointerReleased {
        x,
        y,
        button: PointerButton::Primary,
    });
    let content = viewer.runtime.app().shown().content_height();
    assert!(
        (viewer.offset() - (content - HEIGHT as f32)).abs() < 1.0,
        "滚到了底：{}",
        viewer.offset()
    );
}

/// 放大到页比面板宽：下边有横着的滚动条，拖到最右看得见页的右边。
#[test]
fn a_page_wider_than_the_panel_scrolls_sideways_with_the_bar_below() {
    let mut document = ten_pages();
    document.set_zoom(2.0).expect("放大一倍");
    render_wanted(&mut document);
    let mut viewer = Viewer::reading(PreviewLoadSurface::MainWindow, document, 1.0);
    viewer.settle();
    // 放大以后停在正中，滑块在中间。
    let y = f64::from(HEIGHT) - 7.0;
    viewer.send(InputEvent::PointerMoved { x: 150.0, y });
    viewer.send(InputEvent::PointerPressed {
        x: 150.0,
        y,
        button: PointerButton::Primary,
    });
    viewer.send(InputEvent::PointerMoved { x: 900.0, y });
    viewer.send(InputEvent::PointerReleased {
        x: 900.0,
        y,
        button: PointerButton::Primary,
    });
    let document = viewer.runtime.app().shown();
    let end = document.content_width() - WIDTH as f32;
    assert!(end > 100.0, "页比面板宽");
    assert!(
        (document.horizontal_offset() - end).abs() < 1.0,
        "到了最右：{}",
        document.horizontal_offset()
    );
}

#[test]
fn a_rendered_page_fades_in_from_blank_paper() {
    let mut viewer = Viewer::reading(PreviewLoadSurface::MainWindow, ten_blank_pages(), 1.0);
    let (x, y) = (WIDTH / 2, 60);
    viewer.frame();
    let paper = viewer.canvas.rgba_at(x, y);
    assert_eq!(paper, [255, 255, 255, 255], "先是白纸");
    // 头一帧报了多大，宿主随后把页渲染好。
    viewer.settle_until(|viewer| ![paper, RED].contains(&viewer.canvas.rgba_at(x, y)));
    let halfway = viewer.canvas.rgba_at(x, y);
    assert!(
        halfway != paper && halfway != RED,
        "淡入到一半：{halfway:?}"
    );
    viewer.settle();
    assert_eq!(viewer.canvas.rgba_at(x, y), RED);
}
