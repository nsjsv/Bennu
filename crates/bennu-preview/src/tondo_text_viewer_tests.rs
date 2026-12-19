//! Tondo 画的文本查看器（[`super::text_viewer`]）：画出看得见的行和行号，滚轮滚、把看得见的范围报给引擎。
//! 不连显示服务器，画到不再动。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use tondo::{Application, Canvas, Damage, FrameContext, InputEvent, Size, WindowRequests};
use tondo_ui::{space, App, Element, Runtime, WindowId, MAIN_WINDOW};

use super::text_viewer;
use crate::engine::test_support::test_engine;
use crate::engine::{PreviewEngine, PreviewLoadSurface};
use crate::entry_icons::EntryIcon;
use crate::preview::PreviewSize;
use crate::preview_message::PreviewMessage;
use crate::text_document::{document_from_bytes, TextJump, TextViewerEvent, TextViewport};
use crate::text_view::TextViewSettings;
use crate::tondo_panel::PreviewHost;

struct Host {
    engine: PreviewEngine,
    sent: Vec<PreviewMessage>,
}

impl PreviewHost for Host {
    fn preview_engine(&self) -> &PreviewEngine {
        &self.engine
    }

    fn dispatch_preview(&mut self, message: PreviewMessage) {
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

    fn picture(&self, _handle: &iced::widget::image::Handle) -> Option<tondo_ui::Image> {
        None
    }

    fn preview_panel_sized(&mut self, _size: PreviewSize) {}

    fn text_view(&self) -> TextViewSettings {
        TextViewSettings::default()
    }
}

impl App for Host {
    fn view(&self, _window: WindowId) -> Element<Self> {
        text_viewer(PathBuf::from(PATH), TextViewSettings::default()).into()
    }
}

/// `document_from_bytes` 打开的文件都叫这个。
const PATH: &str = "/tmp/text-preview-test.txt";
const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;

fn lines(count: usize) -> Vec<u8> {
    (0..count)
        .map(|index| format!("line {index}\n"))
        .collect::<String>()
        .into_bytes()
}

struct Viewer {
    runtime: Runtime<Host>,
    canvas: Canvas,
    now: Instant,
}

impl Viewer {
    fn showing(bytes: Vec<u8>) -> Self {
        let mut engine = test_engine(PreviewLoadSurface::RightDockedPanel);
        engine.text_preview_document = Some(document_from_bytes(bytes, TextJump::Start));
        let mut runtime = Runtime::new(Host {
            engine,
            sent: Vec::new(),
        });
        runtime.configure(
            MAIN_WINDOW,
            Size {
                width: WIDTH,
                height: HEIGHT,
            },
            1.0,
        );
        let mut viewer = Self {
            runtime,
            canvas: Canvas::new(WIDTH, HEIGHT),
            now: Instant::now(),
        };
        viewer.settle();
        viewer
    }

    fn settle(&mut self) {
        for _ in 0..600 {
            self.runtime.paint(
                MAIN_WINDOW,
                FrameContext {
                    now: self.now,
                    previous_frame: Duration::ZERO,
                },
                &mut self.canvas,
                &mut Damage::default(),
            );
            self.now += Duration::from_micros(16_667);
            if !self.runtime.wants_frame(MAIN_WINDOW) {
                match self.runtime.next_wakeup(MAIN_WINDOW) {
                    Some(at) => self.now = self.now.max(at),
                    None => return,
                }
            }
        }
        panic!("一直在要帧");
    }

    fn reports(&self) -> Vec<TextViewport> {
        self.runtime
            .app()
            .sent
            .iter()
            .filter_map(|message| match message {
                PreviewMessage::TextViewer(TextViewerEvent::ViewportChanged(viewport)) => {
                    Some(*viewport)
                }
                _ => None,
            })
            .collect()
    }

    /// 正文区里有字的像素行（底色是窗口色，字和底不一样）。
    fn rows_inked(&self) -> usize {
        let background = self.canvas.rgba_at(WIDTH - 2, HEIGHT - 2);
        (0..HEIGHT)
            .filter(|&y| (60..WIDTH - 10).any(|x| self.canvas.rgba_at(x, y) != background))
            .count()
    }
}

#[test]
fn visible_lines_are_drawn_and_reported() {
    let viewer = Viewer::showing(lines(100));
    assert!(viewer.rows_inked() > 50, "画出了好几行字");
    let reports = viewer.reports();
    let last = reports.last().expect("报了看得见的范围");
    assert_eq!(last.first_row, 0);
    assert!(last.last_row > 0, "看得见不止一行");
    assert!(!last.at_bottom);
}

#[test]
fn the_wheel_scrolls_down_and_reports_the_new_range() {
    let mut viewer = Viewer::showing(lines(100));
    viewer.runtime.input(
        MAIN_WINDOW,
        InputEvent::Scroll {
            x: 200.0,
            y: 150.0,
            axis: tondo::Axis::Vertical,
            delta: tondo::ScrollDelta::Steps(3.0),
        },
        &mut WindowRequests::default(),
    );
    viewer.settle();
    let last = *viewer.reports().last().expect("报了");
    assert!(last.first_row > 0, "滚下去了：{last:?}");
}

#[test]
fn an_empty_file_says_so() {
    let viewer = Viewer::showing(Vec::new());
    assert!(viewer.rows_inked() > 0, "写着空文件");
    assert!(viewer.reports().is_empty(), "没有行，不报");
}
