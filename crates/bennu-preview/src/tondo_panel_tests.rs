//! Tondo 画的预览面板（[`super::docked_preview`]）：不连显示服务器，画到不再动，看读屏软件那边写着什么、点了交回什么。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use file_core::FileKind;
use tondo::{
    Application, Canvas, Damage, FrameContext, InputEvent, PointerButton, Size, WindowRequests,
};
use tondo_ui::{space, App, Element, Runtime, WindowId, MAIN_WINDOW};

use super::{docked_preview, PreviewHost};
use crate::engine::test_support::test_engine;
use crate::engine::{PreviewEngine, PreviewLoadSurface};
use crate::entry_icons::EntryIcon;
use crate::preview::{FileFacts, PreviewContent, PreviewState};
use crate::preview_message::PreviewMessage;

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
}

impl App for Host {
    fn view(&self, _window: WindowId) -> Element<Self> {
        docked_preview(self)
    }
}

const WIDTH: u32 = 320;
const HEIGHT: u32 = 400;

struct Panel {
    runtime: Runtime<Host>,
    canvas: Canvas,
    now: Instant,
}

impl Panel {
    fn showing(preview: PreviewState) -> Self {
        let mut engine = test_engine(PreviewLoadSurface::RightDockedPanel);
        engine.preview = Some(preview);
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
        let mut panel = Self {
            runtime,
            canvas: Canvas::new(WIDTH, HEIGHT),
            now: Instant::now(),
        };
        panel.settle();
        panel
    }

    fn settle(&mut self) {
        for _ in 0..240 {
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
                return;
            }
        }
        panic!("一直在要帧");
    }

    fn find(&mut self, words: &str) -> Option<(f64, f64)> {
        let tree = self.runtime.accessibility_tree(MAIN_WINDOW);
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(words) || node.value() == Some(words))
            .and_then(|(_, node)| node.bounds())
            .map(|rect| ((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0))
    }

    fn click(&mut self, (x, y): (f64, f64)) {
        for event in [
            InputEvent::PointerMoved { x, y },
            InputEvent::PointerPressed {
                x,
                y,
                button: PointerButton::Primary,
            },
            InputEvent::PointerReleased {
                x,
                y,
                button: PointerButton::Primary,
            },
        ] {
            self.runtime
                .input(MAIN_WINDOW, event, &mut WindowRequests::default());
            self.settle();
        }
    }
}

#[test]
fn a_file_without_a_preview_shows_its_name_type_and_size() {
    let mut panel = Panel::showing(PreviewState::Ready(PreviewContent::FileFacts(FileFacts {
        path: PathBuf::from("/data/disk.img"),
        kind: FileKind::File,
        type_name: Some("Raw disk image".to_owned()),
        size: Some(2048),
    })));
    assert!(panel.find("disk.img").is_some(), "写着名字");
    assert!(
        panel
            .find("Raw\u{a0}disk\u{a0}image\u{a0}· 2.0\u{a0}KiB")
            .is_some(),
        "下面一行类型 · 大小"
    );
}

#[test]
fn an_image_that_failed_offers_to_try_again() {
    let path = PathBuf::from("/data/broken.png");
    let mut panel = Panel::showing(PreviewState::ImageError {
        path: path.clone(),
        error: "Could not decode".to_owned(),
    });
    assert!(panel.find("Could not decode").is_some());
    let retry = panel.find("Retry").expect("有重试");
    panel.click(retry);
    assert!(matches!(
        panel.runtime.app().sent[..],
        [PreviewMessage::RetryImagePreview(ref retried)] if *retried == path
    ));
}
