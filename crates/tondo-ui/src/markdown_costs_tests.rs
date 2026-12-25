//! 长 Markdown 花多少：第一帧、滚动、跳到末尾各要多久，常驻内存涨多少。只在优化构建里手动跑：
//! `cargo test --profile fast -p tondo-ui long_page_costs -- --ignored --nocapture`。

use std::sync::Arc;
use std::time::{Duration, Instant};

use tondo::{
    Application, Axis, Canvas, Damage, FrameContext, InputEvent, Key, KeyInput, PointerButton,
    ScrollDelta, Size, WindowRequests, MAIN_WINDOW,
};

use super::Runtime;
use crate::markdown::{markdown_editor, Document, Draft};
use crate::{container, markdown, scroll, App, Element, Tone, WindowId};

const WIDTH: u32 = 900;
const HEIGHT: u32 = 1200;

/// 一节大约两千字节：标题、两段正文、列表、代码、表格。
const SECTION: &str = "## 第一节 Section heading\n\n\
一段两百字左右的正文，有**粗体**、*斜体*、`代码`和[链接](https://x.y)。The quick brown fox jumps over the lazy dog, \
again and again, to fill the line. 再写几句中文，凑够一段平常的长度，换行、折行都有。\n\n\
Another paragraph in plain English that wraps over a few lines so that the estimate has something to be wrong about, \
with **bold words**, `inline_code()` and nothing else of interest to anyone reading it.\n\n\
- 第一项\n- second item with some more words in it\n  - nested\n- [x] done\n\n\
```rust\nfn main() {\n    let greeting = \"hello\";\n    println!(\"{greeting}\"); // 打个招呼\n}\n```\n\n\
| Name | Size | Kind |\n| :- | -: | :-: |\n| a.txt | 1 KB | text |\n| 照片.jpg | 2 MB | image |\n\n\
> 引用的一段话，也有一点长。\n\n";

struct Reading {
    document: Arc<Document>,
    draft: Option<Draft>,
}

impl App for Reading {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let page: Element<Self> = match &self.draft {
            Some(draft) => markdown_editor(draft).into(),
            None => markdown(Arc::clone(&self.document)).into(),
        };
        container(scroll(container(page).padding(16)))
            .background(Tone::Card)
            .into()
    }
}

struct Bench {
    runtime: Runtime<Reading>,
    canvas: Canvas,
    now: Instant,
}

impl Bench {
    fn send(&mut self, event: InputEvent) -> Duration {
        self.runtime.test_clock = Some(self.now);
        let started = Instant::now();
        self.runtime
            .input(MAIN_WINDOW, event, &mut WindowRequests::default());
        started.elapsed()
    }

    /// 到整篇末尾：编辑器按 Ctrl+End，只读的由外面的滚动区接 End。
    fn go_to_end(&mut self, editing: bool) -> Duration {
        self.send(InputEvent::Key(KeyInput {
            key: Key::End,
            text: None,
            modifiers: tondo::Modifiers {
                ctrl: editing,
                ..Default::default()
            },
        }))
    }

    /// 画到停：每一帧多久。
    fn settle(&mut self) -> Vec<Duration> {
        let mut frames = Vec::new();
        while self.runtime.wants_frame(MAIN_WINDOW) && frames.len() < 600 {
            let frame = FrameContext {
                now: self.now,
                previous_frame: Duration::ZERO,
            };
            self.now += Duration::from_micros(16_667);
            let started = Instant::now();
            self.runtime
                .paint(MAIN_WINDOW, frame, &mut self.canvas, &mut Damage::default());
            frames.push(started.elapsed());
        }
        frames
    }
}

fn report(what: &str, mut frames: Vec<Duration>) {
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    frames.sort();
    println!(
        "{what}：{} 帧，中位 {:.2} ms，最慢 {:.2} ms，合计 {:.0} ms，常驻 {} MB",
        frames.len(),
        ms(frames[frames.len() / 2]),
        ms(frames[frames.len() - 1]),
        ms(frames.iter().sum()),
        resident_mib(),
    );
}

fn resident_mib() -> usize {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
    let pages: usize = statm.split(' ').nth(1).unwrap().parse().unwrap();
    pages * 4096 / (1 << 20)
}

#[test]
#[ignore = "量的时候手动跑"]
fn long_page_costs() {
    for (kib, editing) in [(200, false), (2048, false), (200, true), (2048, true)] {
        let source = SECTION.repeat((kib << 10) / SECTION.len());
        let started = Instant::now();
        let document = Arc::new(Document::parse(&source));
        println!(
            "== {kib} KB，{}，{} 块，解析 {:.0} ms，常驻 {} MB",
            if editing { "编辑器" } else { "只读" },
            document.blocks().len(),
            started.elapsed().as_secs_f64() * 1000.0,
            resident_mib(),
        );
        let mut runtime = Runtime::new(Reading {
            document,
            draft: editing.then(|| Draft::new(&source)),
        });
        runtime.windows();
        runtime.configure(
            MAIN_WINDOW,
            Size {
                width: WIDTH,
                height: HEIGHT,
            },
            1.0,
        );
        let mut bench = Bench {
            runtime,
            canvas: Canvas::new(WIDTH, HEIGHT),
            now: Instant::now(),
        };
        report("第一次显示", bench.settle());
        let middle = (f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0);
        let mut rolling = Vec::new();
        for _ in 0..60 {
            bench.send(InputEvent::Scroll {
                x: middle.0,
                y: middle.1,
                axis: Axis::Vertical,
                delta: ScrollDelta::Steps(3.0),
            });
            rolling.extend(bench.settle());
        }
        report("滚轮往下滚", rolling);
        for pressed in [true, false] {
            let (x, y) = middle;
            let button = PointerButton::Primary;
            bench.send(match pressed {
                true => InputEvent::PointerPressed { x, y, button },
                false => InputEvent::PointerReleased { x, y, button },
            });
        }
        bench.settle();
        let handled = bench.go_to_end(editing);
        println!("按 End 处理 {:.2} ms", handled.as_secs_f64() * 1000.0);
        report("跳到末尾", bench.settle());
        if editing {
            let mut typing = Vec::new();
            for letter in "打几个字".chars() {
                typing.push(bench.send(InputEvent::Key(KeyInput {
                    key: Key::Other,
                    text: Some(letter.to_string()),
                    modifiers: Default::default(),
                })));
                typing.extend(bench.settle());
            }
            report("在末尾打字", typing);
        }
    }
}
