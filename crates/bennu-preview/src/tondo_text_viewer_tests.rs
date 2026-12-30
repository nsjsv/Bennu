//! Tondo 画的文本查看器（[`super::text_viewer`]）：画出看得见的行和行号，滚轮滚、把看得见的范围报给引擎。
//! 不连显示服务器，画到不再动。

use std::time::{Duration, Instant};

use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::icons::IconSymbol;
use tondo::{
    Application, Canvas, Damage, FrameContext, InputEvent, KeyInput, Modifiers, PointerButton,
    Size, Transfer, WindowRequests,
};
use tondo_ui::readable::check_readable;
use tondo_ui::{space, App, Element, Handle, Runtime, WindowId, MAIN_WINDOW};

use super::{text_viewer, BAR_WIDTH};
use crate::engine::test_support::test_engine;
use crate::engine::{PreviewEngine, PreviewLoadSurface};
use crate::entry_icons::EntryIcon;
use crate::preview::PreviewSize;
use crate::preview_message::PreviewMessage;
use crate::text_document::test_support::execute;
use crate::text_document::{
    document_from_bytes, TextJump, TextPreviewDocument, TextRead, TextViewerEvent, TextViewport,
};
use crate::text_view::TextViewSettings;
use crate::tondo_panel::PreviewHost;

struct Host {
    engine: PreviewEngine,
    sent: Vec<PreviewMessage>,
    view: TextViewSettings,
    /// 像引擎那样替文档读：在读的那些，下一件事来的时候读完（读得没有拖得快）。`None` 是只记消息。
    reading: Option<Vec<TextRead>>,
    elsewhere: Option<Handle<Self>>,
}

impl PreviewHost for Host {
    fn preview_engine(&self) -> &PreviewEngine {
        &self.engine
    }

    fn dispatch_preview(&mut self, message: PreviewMessage) {
        let document = self.engine.text_preview_document.as_mut();
        if let Some((document, reading)) = document.zip(self.reading.as_mut()) {
            let earlier = std::mem::take(reading);
            match &message {
                PreviewMessage::TextViewer(TextViewerEvent::JumpRequested(jump)) => {
                    reading.extend(document.jump_to(*jump));
                }
                PreviewMessage::TextViewer(TextViewerEvent::ViewportChanged(viewport)) => {
                    reading.extend(document.accept_viewport(*viewport));
                }
                _ => {}
            }
            for read in earlier {
                reading.extend(execute(document, read));
            }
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
        None
    }

    fn preview_panel_sized(&mut self, _surface: PreviewLoadSurface, _size: PreviewSize) {}

    fn text_view(&self) -> TextViewSettings {
        self.view
    }
}

impl App for Host {
    fn started(&mut self, handle: Handle<Self>) {
        self.elsewhere = Some(handle);
    }

    fn view(&self, _window: WindowId) -> Element<Self> {
        let document = self
            .engine
            .text_preview_document
            .as_ref()
            .expect("开着文档");
        let bar = crate::tondo_find_bar::find_bar(self, document);
        let viewer = text_viewer(document, self.view).find_open(bar.is_some());
        let mut parts: Vec<Element<Self>> = bar.into_iter().collect();
        parts.push(viewer.into());
        tondo_ui::column(parts).into()
    }
}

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
        Self::with(document_from_bytes(bytes, TextJump::Start))
    }

    fn with(document: TextPreviewDocument) -> Self {
        Self::hosted(document, TextViewSettings::default(), None)
    }

    fn hosted(
        document: TextPreviewDocument,
        view: TextViewSettings,
        reading: Option<Vec<TextRead>>,
    ) -> Self {
        Self::hosted_in(WIDTH, document, view, reading)
    }

    fn hosted_in(
        width: u32,
        document: TextPreviewDocument,
        view: TextViewSettings,
        reading: Option<Vec<TextRead>>,
    ) -> Self {
        let mut engine = test_engine(PreviewLoadSurface::MainWindow);
        engine.text_preview_document = Some(document);
        let mut runtime = Runtime::new(Host {
            engine,
            sent: Vec::new(),
            view,
            reading,
            elsewhere: None,
        });
        runtime.configure(
            MAIN_WINDOW,
            Size {
                width,
                height: HEIGHT,
            },
            1.0,
        );
        let mut viewer = Self {
            runtime,
            canvas: Canvas::new(width, HEIGHT),
            now: Instant::now(),
        };
        viewer.settle();
        viewer
    }

    /// 窗口变成这么宽，画到不动。
    fn resize(&mut self, width: u32) {
        let size = Size {
            width,
            height: HEIGHT,
        };
        self.runtime.configure(MAIN_WINDOW, size, 1.0);
        self.canvas = Canvas::new(width, HEIGHT);
        self.settle();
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
        for _ in 0..600 {
            self.frame();
            if !self.runtime.wants_frame(MAIN_WINDOW) {
                match self.runtime.next_wakeup(MAIN_WINDOW) {
                    Some(at) => self.now = self.now.max(at),
                    None => return,
                }
            }
        }
        panic!("一直在要帧");
    }

    /// 别处交来一件事 `change`（复制的进度、缩略图好了），下一帧画了哪些地方。
    fn told(&mut self, change: impl FnOnce(&mut Host) + Send + 'static) -> Damage {
        let handle = self.runtime.app().elsewhere.clone().expect("开始时给了");
        handle.update(change);
        self.runtime.woken();
        let mut drawn = Damage::default();
        let frame = FrameContext {
            now: self.now,
            previous_frame: Duration::ZERO,
        };
        self.runtime
            .paint(MAIN_WINDOW, frame, &mut self.canvas, &mut drawn);
        drawn
    }

    /// 发一个输入，画到不动，交回窗口要做的事（复制、主选区）。
    fn send(&mut self, event: InputEvent) -> WindowRequests {
        let mut requests = WindowRequests::default();
        self.runtime.input(MAIN_WINDOW, event, &mut requests);
        self.settle();
        requests
    }

    fn press(&mut self, x: f64, y: f64) -> WindowRequests {
        self.send(InputEvent::PointerMoved { x, y });
        self.send(InputEvent::PointerPressed {
            x,
            y,
            button: PointerButton::Primary,
        })
    }

    fn release(&mut self, x: f64, y: f64) -> WindowRequests {
        self.send(InputEvent::PointerReleased {
            x,
            y,
            button: PointerButton::Primary,
        })
    }

    fn ctrl(&mut self, letter: &str) -> WindowRequests {
        self.send(InputEvent::Key(KeyInput {
            key: tondo::Key::Other,
            text: Some(letter.to_owned()),
            modifiers: Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
        }))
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

    /// 屏幕上的和现在整个重画一遍的一样：内容换了却没重画，屏幕上还留着旧的。
    fn assert_the_screen_is_up_to_date(&mut self) {
        let mut afresh = Canvas::new(WIDTH, HEIGHT);
        self.runtime.paint(
            MAIN_WINDOW,
            FrameContext {
                now: self.now,
                previous_frame: Duration::ZERO,
            },
            &mut afresh,
            &mut Damage::default(),
        );
        let stale = (0..HEIGHT)
            .filter(|&y| (0..WIDTH).any(|x| self.canvas.rgba_at(x, y) != afresh.rgba_at(x, y)))
            .count();
        assert_eq!(stale, 0, "有 {stale} 行像素还是旧的");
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

/// 第一行字在哪一行像素上（按画出来的找），和一行多高。
fn first_line(viewer: &Viewer) -> (f64, f64) {
    let background = viewer.canvas.rgba_at(WIDTH - 2, HEIGHT - 2);
    let inked: Vec<u32> = (0..HEIGHT)
        .filter(|&y| (60..WIDTH - 10).any(|x| viewer.canvas.rgba_at(x, y) != background))
        .collect();
    let top = inked[0];
    // 第一行的字底下有一段空白：空白结束的地方是第二行。只有一行时按字的高度算。
    let height = match inked.windows(2).find(|pair| pair[1] > pair[0] + 1) {
        Some(gap) => f64::from(gap[1] - top),
        None => f64::from(inked.last().expect("有字") - top + 1),
    };
    (f64::from(top) + height / 2.0, height)
}

#[test]
fn dragging_selects_and_ctrl_c_copies_what_was_selected() {
    let mut viewer = Viewer::showing(lines(100));
    let (y, height) = first_line(&viewer);
    // 从第一行最左拖到第三行中间：选中「line 0\nline 1\nli」这样的一段。
    viewer.press(40.0, y);
    viewer.send(InputEvent::PointerMoved {
        x: 80.0,
        y: y + 1.0,
    });
    viewer.send(InputEvent::PointerMoved {
        x: 75.0,
        y: y + 2.0 * height,
    });
    let released = viewer.release(75.0, y + 2.0 * height);
    let primary = released.primary.expect("松手写主选区");
    assert!(primary.starts_with("line 0\nline 1\n"), "{primary:?}");
    let copied = viewer.ctrl("c").copy.expect("Ctrl+C 复制");
    assert_eq!(copied, Transfer::Text(primary));
    let cursor = viewer.reports().last().and_then(|viewport| viewport.cursor);
    assert!(cursor.is_some_and(|cursor| cursor.row > 0), "光标报给引擎");
}

#[test]
fn a_double_click_selects_a_word() {
    let mut viewer = Viewer::showing(b"hello world\n".to_vec());
    let (y, _) = first_line(&viewer);
    viewer.press(65.0, y);
    viewer.release(65.0, y);
    viewer.press(65.0, y);
    viewer.release(65.0, y);
    let copied = viewer.ctrl("c").copy.expect("复制选中的词");
    assert_eq!(copied, Transfer::Text("hello".to_owned()));
}

/// 双击以后按着拖按词扩，三击按段扩：按下时选的那一个一直选着，往前拖也一样。
#[test]
fn dragging_after_a_double_or_triple_click_goes_by_words_or_lines() {
    let copied = |clicks: usize, from: (f64, f64), to: (f64, f64)| {
        let mut viewer = Viewer::showing(b"alpha beta gamma\nsecond line\nthird\n".to_vec());
        let (y, height) = first_line(&viewer);
        let at = |(x, row): (f64, f64)| (x, y + row * height);
        let ((x, y), (to_x, to_y)) = (at(from), at(to));
        for _ in 1..clicks {
            viewer.press(x, y);
            viewer.release(x, y);
        }
        viewer.press(x, y);
        viewer.send(InputEvent::PointerMoved { x: to_x, y: to_y });
        let primary = viewer.release(to_x, to_y).primary;
        let copied = viewer.ctrl("c").copy;
        assert_eq!(copied, primary.map(Transfer::Text), "松手写主选区");
        copied
    };
    let text = |text: &str| Some(Transfer::Text(text.to_owned()));
    let (alpha, beta) = ((60.0, 0.0), (105.0, 0.0));
    assert_eq!(copied(2, alpha, beta), text("alpha beta"));
    assert_eq!(copied(2, beta, alpha), text("alpha beta"));
    assert_eq!(copied(2, beta, (60.0, 1.0)), text("beta gamma\nsecond"));
    assert_eq!(
        copied(3, (60.0, 1.0), beta),
        text("alpha beta gamma\nsecond line")
    );
}

#[test]
fn ctrl_a_selects_from_the_start_to_the_end_of_the_file() {
    let mut viewer = Viewer::showing(lines(3));
    let (y, _) = first_line(&viewer);
    viewer.press(100.0, y);
    viewer.release(100.0, y);
    let selected = viewer.ctrl("a").primary.expect("全选写主选区");
    // 最后的换行后面没有行，不带。
    assert_eq!(selected, "line 0\nline 1\nline 2");
}

#[test]
fn matches_are_marked_and_esc_in_the_bar_closes_it() {
    // 偏黄的像素：红、绿都比蓝高出一截（深浅主题的底上都是）。
    let yellow = |viewer: &Viewer| {
        let mut count = 0;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let [r, g, b, _] = viewer.canvas.rgba_at(x, y);
                let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
                if r - b > 30 && g - b > 15 {
                    count += 1;
                }
            }
        }
        count
    };
    let plain = yellow(&Viewer::showing(lines(30)));
    let mut document = document_from_bytes(lines(30), TextJump::Start);
    let reads = document.open_search(None);
    crate::text_document::test_support::settle(&mut document, reads);
    let reads = document.set_search_text("line 1".to_owned());
    crate::text_document::test_support::settle(&mut document, reads);
    let mut viewer = Viewer::with(document);
    // 「line 1」「line 10」……都标了浅黄的底。
    assert!(
        yellow(&viewer) > plain + 50,
        "标出了匹配：{} 对 {plain}",
        yellow(&viewer)
    );
    // 条里的输入框一打开就拿着焦点：Esc 关条。
    viewer.send(InputEvent::Key(KeyInput {
        key: tondo::Key::Escape,
        text: None,
        modifiers: Modifiers::default(),
    }));
    assert!(viewer.runtime.app().sent.iter().any(|message| matches!(
        message,
        PreviewMessage::TextViewer(TextViewerEvent::Find(
            crate::text_document::FindEvent::Close
        ))
    )));
}

#[test]
fn dragging_the_scroll_bar_to_the_bottom_shows_the_end() {
    let mut viewer = Viewer::showing(lines(100));
    // 滚动条贴着右边，滑块在最上面。
    let x = f64::from(WIDTH) - 7.0;
    viewer.press(x, 20.0);
    viewer.send(InputEvent::PointerMoved {
        x,
        y: f64::from(HEIGHT) + 200.0,
    });
    viewer.release(x, f64::from(HEIGHT) + 200.0);
    let last = *viewer.reports().last().expect("报了");
    assert!(last.at_bottom, "到底了：{last:?}");
}

/// 每一行都折成好几行的文章：拖一次、跳一次就到最后一行，不用一次次往下凑。
#[test]
fn one_drag_or_one_jump_reaches_the_end_of_wrapped_text() {
    let text = "a line much longer than the window is wide ".repeat(4) + "\n";
    let rows = 400;
    let last_row = ((rows - 1) * text.len()) as u64;
    let bytes = text.repeat(rows).into_bytes();
    let mut dragged = Viewer::showing(bytes.clone());
    let (x, below) = (f64::from(WIDTH) - 7.0, f64::from(HEIGHT) + 200.0);
    dragged.press(x, 20.0);
    dragged.send(InputEvent::PointerMoved { x, y: below });
    dragged.release(x, below);
    let jumped = Viewer::with(document_from_bytes(bytes, TextJump::End));
    for (how, viewer) in [("拖滚动条", dragged), ("跳到末尾", jumped)] {
        let last = *viewer.reports().last().expect("报了");
        assert!(last.at_bottom, "{how}：{last:?}");
        assert_eq!(last.last_row, last_row, "{how}看得见最后一行");
    }
}

/// 拖着滑块，画面就跟着换，不用等滚一下。
#[test]
fn dragging_the_scroll_bar_repaints_the_text() {
    let mut viewer = Viewer::showing(lines(100));
    let x = f64::from(WIDTH) - 7.0;
    viewer.press(x, 20.0);
    viewer.send(InputEvent::PointerMoved { x, y: 150.0 });
    let last = *viewer.reports().last().expect("报了");
    assert!(last.first_row > 0, "拖下去了：{last:?}");
    viewer.assert_the_screen_is_up_to_date();
}

/// 大文件拖着不停、读的赶不上拖的：路过的地方照样显示出来，最后停在松手的地方。
#[test]
fn dragging_through_a_large_file_shows_the_places_on_the_way() {
    let document = document_from_bytes(lines(200_000), TextJump::Start);
    let len = document.len() as f64;
    let mut viewer = Viewer::hosted(document, TextViewSettings::default(), Some(Vec::new()));
    let x = f64::from(WIDTH) - 7.0;
    viewer.press(x, 20.0);
    let before = viewer.reports().len();
    // 一下接一下拖，中间不等画到不动。
    for y in [80.0, 110.0, 140.0, 170.0, 200.0] {
        viewer.runtime.input(
            MAIN_WINDOW,
            InputEvent::PointerMoved { x, y },
            &mut WindowRequests::default(),
        );
        viewer.frame();
        viewer.frame();
    }
    let on_the_way = viewer.reports()[before..]
        .iter()
        .filter(|report| (0.1..0.6).contains(&(report.first_row as f64 / len)))
        .count();
    assert!(on_the_way > 1, "路上显示过的地方：{on_the_way}");
    viewer.release(x, 200.0);
    let last = viewer.reports().last().expect("报了").first_row as f64 / len;
    assert!((0.65..0.75).contains(&last), "停在松手的地方：{last}");
    viewer.assert_the_screen_is_up_to_date();
}

/// 不换行、有放不下的长行：下边有横着的滚动条，拖到最右看得见行尾。换行时没有。
#[test]
fn long_lines_scroll_sideways_with_the_bar_below() {
    let y = HEIGHT - 7;
    let showing = |wrap| {
        let line = format!("start {} finish\n", "x".repeat(300));
        let document = document_from_bytes(line.repeat(50).into_bytes(), TextJump::Start);
        let view = TextViewSettings {
            wrap,
            ..TextViewSettings::default()
        };
        Viewer::hosted(document, view, None)
    };
    let has_bar = |viewer: &Viewer| {
        let blank = viewer.canvas.rgba_at(WIDTH - 2, HEIGHT - 2);
        (0..WIDTH - 20).any(|x| viewer.canvas.rgba_at(x, y) != blank)
    };
    assert!(!has_bar(&showing(true)));

    let mut viewer = showing(false);
    assert!(has_bar(&viewer));
    let y = f64::from(y);
    viewer.press(60.0, y);
    viewer.send(InputEvent::PointerMoved { x: 900.0, y });
    viewer.release(900.0, y);
    viewer.assert_the_screen_is_up_to_date();
    viewer.press(360.0, 20.0);
    viewer.release(360.0, 20.0);
    viewer.press(360.0, 20.0);
    viewer.release(360.0, 20.0);
    let copied = viewer.ctrl("c").copy;
    assert_eq!(copied, Some(Transfer::Text("finish".to_owned())));
}

#[test]
fn copying_too_much_says_so_and_selecting_it_does_not() {
    let line = "x".repeat(1023) + "\n";
    let mut viewer = Viewer::showing(line.repeat(16 * 1024).into_bytes());
    let refused = |viewer: &Viewer| {
        let refusals = viewer.runtime.app().sent.iter().filter(|message| {
            matches!(
                message,
                PreviewMessage::TextViewer(TextViewerEvent::CopyRefused)
            )
        });
        refusals.count()
    };
    viewer.press(100.0, 20.0);
    viewer.release(100.0, 20.0);
    viewer.ctrl("a");
    assert_eq!(refused(&viewer), 0, "选上就写的主选区不打扰人");
    assert!(viewer.ctrl("c").copy.is_none());
    assert_eq!(refused(&viewer), 1);
}

#[test]
fn a_right_click_opens_the_copy_menu() {
    let mut viewer = Viewer::showing(lines(10));
    let (y, _) = first_line(&viewer);
    viewer.send(InputEvent::PointerMoved { x: 100.0, y });
    viewer.send(InputEvent::PointerPressed {
        x: 100.0,
        y,
        button: PointerButton::Secondary,
    });
    assert_eq!(viewer.runtime.popups(MAIN_WINDOW).len(), 1, "弹出了菜单");
}

/// 应用里每来一件事都重新描述一遍：文档没变，一屏的字就不重排、不重画。
#[test]
fn news_about_something_else_does_not_draw_the_text_again() {
    let mut viewer = Viewer::showing(lines(1000));
    assert!(viewer.told(|_| {}).is_empty());

    let jumped = viewer.told(|host| {
        let document = host.engine.text_preview_document.as_mut();
        let document = document.expect("开着文档");
        let reads = document.jump_to(TextJump::Offset(400));
        crate::text_document::test_support::settle(document, reads);
    });
    assert!(!jumped.is_empty(), "文档变了照样画");
}

/// 滑着的时候不是每一帧都报，停下来的那一下总要报：状态栏上的行号、文件改写后回到哪都看最后一份。
#[test]
fn where_a_touchpad_glide_ends_is_reported() {
    let document = document_from_bytes(lines(1000), TextJump::Start);
    let mut viewer = Viewer::hosted(document, TextViewSettings::default(), Some(Vec::new()));
    let touch = |viewer: &mut Viewer, delta| {
        let event = InputEvent::Scroll {
            x: 200.0,
            y: 150.0,
            axis: tondo::Axis::Vertical,
            delta,
        };
        (viewer.runtime).input(MAIN_WINDOW, event, &mut WindowRequests::default());
        viewer.frame();
    };
    for _ in 0..6 {
        touch(&mut viewer, tondo::ScrollDelta::Pixels(25.0));
    }
    touch(&mut viewer, tondo::ScrollDelta::Released);
    viewer.settle();
    let glided = *viewer.reports().last().expect("报了");
    // 点一下总要排一次版、报一次：报的除了光标都和停下时一样。
    viewer.press(100.0, 100.0);
    let there = *viewer.reports().last().expect("报了");
    assert!(there.first_row > 0, "滑下去了：{there:?}");
    assert_eq!(glided.first_row, there.first_row);
}

/// 全选也挪光标：状态栏跟着写最后一行，不等别的事来带一下。
#[test]
fn selecting_everything_reports_the_cursor() {
    let mut viewer = Viewer::showing(lines(1000));
    viewer.press(100.0, 20.0);
    viewer.release(100.0, 20.0);
    viewer.ctrl("a");
    let cursor = viewer.reports().last().and_then(|viewport| viewport.cursor);
    let len = document_from_bytes(lines(1000), TextJump::Start).len();
    assert_eq!(cursor.map(|cursor| cursor.row), Some(len));
}

/// 拉宽、拉窄以后和本来就这么宽的画得一样：在画面里的行也按新的宽重新折。
#[test]
fn a_new_width_wraps_the_lines_in_sight_again() {
    let text = format!("{}\n", "several words that need wrapping ".repeat(6)).repeat(3);
    let document = || document_from_bytes(text.clone().into_bytes(), TextJump::Start);
    let mut viewer = Viewer::with(document());
    for width in [700, 250, WIDTH] {
        viewer.resize(width);
        let fresh = Viewer::hosted_in(width, document(), TextViewSettings::default(), None);
        // 右边的滚动条不比：滑块多长看量过几段的高，拉过的量得多。
        let words = width - BAR_WIDTH as u32;
        let stale = (0..HEIGHT)
            .filter(|&y| {
                (0..words).any(|x| viewer.canvas.rgba_at(x, y) != fresh.canvas.rgba_at(x, y))
            })
            .count();
        assert_eq!(stale, 0, "宽 {width} 时有 {stale} 行像素还是照旧的宽折的");
    }
}

/// 一段很长的字看到中间时拉宽、拉窄：顶上还是原来那几个字，不跳到别处。
#[test]
fn a_new_width_keeps_the_words_being_read_at_the_top() {
    let text: String = (1000..3000).map(|word| format!("{word} ")).collect();
    let mut viewer = Viewer::showing(text.into_bytes());
    viewer.send(InputEvent::Scroll {
        x: 200.0,
        y: 100.0,
        axis: tondo::Axis::Vertical,
        delta: tondo::ScrollDelta::Steps(40.0),
    });
    // 顶上那一行里划过去选几个数，第一个可能只划到一半，看第二个。
    let top_word = |viewer: &mut Viewer| -> i32 {
        // 先在别处点一下，不和上一回的连成双击、三击。
        viewer.press(60.0, 200.0);
        viewer.release(60.0, 200.0);
        viewer.press(60.0, 30.0);
        viewer.send(InputEvent::PointerMoved { x: 200.0, y: 30.0 });
        viewer.release(200.0, 30.0);
        match viewer.ctrl("c").copy {
            Some(Transfer::Text(words)) => {
                let word = words.split(' ').nth(1).expect("划过了好几个数");
                word.parse().expect("字全是数")
            }
            _ => panic!("没选中"),
        }
    };
    let before = top_word(&mut viewer);
    assert!(before > 1100, "先滚到这一段的中间：{before}");
    for width in [700, 250, WIDTH] {
        viewer.resize(width);
        let after = top_word(&mut viewer);
        assert!(
            (after - before).abs() < 30,
            "宽 {width}：{before} → {after}"
        );
    }
}
