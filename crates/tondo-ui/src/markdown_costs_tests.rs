//! 长 Markdown 花多少：第一帧、滚动、跳到末尾各要多久，常驻内存涨多少。只在优化构建里手动跑：
//! `cargo test --profile fast -p tondo-ui long_page_costs -- --ignored --nocapture`。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tondo::{
    Application, Axis, Canvas, Damage, FrameContext, Image, InputEvent, Key, KeyInput,
    PointerButton, ScrollDelta, Size, WindowRequests, MAIN_WINDOW,
};

use super::Runtime;
use crate::markdown::{markdown_editor, Document, Draft, PictureAnswer, PictureWanted, Pictures};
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

/// 同样大的一节，全用 HTML 写。
const HTML_SECTION: &str = "<div align=\"center\">\n  <h2>第一节 Section heading</h2>\n  \
<p>一段两百字左右的正文，有<b>粗体</b>、<i>斜体</i>、<code>代码</code>和<a href=\"https://x.y\">链接</a>。\
The quick brown fox jumps over the lazy dog, again and again, to fill the line. 再写几句中文，凑够一段平常的长度。</p>\n</div>\n\n\
Press <kbd>Ctrl</kbd>+<kbd>K</kbd>, then wait for a while: H<sub>2</sub>O and x<sup>2</sup>,<br>with <b>bold words</b> \
and nothing else of interest to anyone reading it.\n\n\
<ul>\n  <li>第一项</li>\n  <li>second item with some more words in it\n    <ul><li>nested</li></ul>\n  </li>\n</ul>\n\n\
<details open>\n<summary>More</summary>\n\n```rust\nfn main() {\n    let greeting = \"hello\";\n}\n```\n\n</details>\n\n\
<table>\n  <tr><th>Name</th><th align=\"right\">Size</th></tr>\n  <tr><td>a.txt</td><td>1 KB</td></tr>\n  \
<tr><td>照片.jpg</td><td>2 MB</td></tr>\n</table>\n\n<blockquote>引用的一段话，也有一点长。</blockquote>\n\n";

/// 每一节后面跟的图多大：占满这一栏，八分之五屏高。
const PICTURE: (u32, u32) = (850, 750);

struct Reading {
    document: Arc<Document>,
    draft: Option<Draft>,
    pictures: Pictures,
}

impl App for Reading {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let page: Element<Self> = match &self.draft {
            Some(draft) => markdown_editor(draft).pictures(&self.pictures).into(),
            None => markdown(Arc::clone(&self.document))
                .pictures(&self.pictures)
                .into(),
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
    wanted: Rc<RefCell<Vec<PictureWanted>>>,
}

impl Bench {
    fn opening(source: &str, editing: bool) -> Self {
        let started = Instant::now();
        let document = Arc::new(Document::parse(source));
        println!(
            "{} 块，解析 {:.0} ms，常驻 {} MB",
            document.blocks().len(),
            started.elapsed().as_secs_f64() * 1000.0,
            resident_mib(),
        );
        let wanted: Rc<RefCell<Vec<PictureWanted>>> = Rc::default();
        let asked = Rc::clone(&wanted);
        let mut runtime = Runtime::new(Reading {
            document,
            pictures: Pictures::new(move |want| asked.borrow_mut().push(want)),
            draft: editing.then(|| Draft::new(source)),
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
        Self {
            runtime,
            canvas: Canvas::new(WIDTH, HEIGHT),
            now: Instant::now(),
            wanted,
        }
    }

    /// 点一下，返回松手那一下处理了多久。
    fn click(&mut self, (x, y): (f64, f64)) -> Duration {
        let button = PointerButton::Primary;
        self.send(InputEvent::PointerPressed { x, y, button });
        self.send(InputEvent::PointerReleased { x, y, button })
    }

    /// 刚要的图都解好了：下一帧就用上。
    fn supply(&mut self) {
        for wanted in self.wanted.take() {
            let (width, height) = PICTURE;
            let pixels = [90, 140, 200, 255].repeat((width * height) as usize);
            let answer = PictureAnswer::Here {
                image: Image::from_rgba(width, height, pixels).unwrap(),
                natural: (width as f32, height as f32),
            };
            self.runtime.common.app.pictures.put(&wanted, answer);
            self.runtime.common.view_stale = true;
        }
    }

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
            self.supply();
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
    let plain = |_: usize| SECTION.to_owned();
    let illustrated = |index: usize| format!("{SECTION}![]({index}.png)\n\n");
    let html = |_: usize| HTML_SECTION.to_owned();
    // 整篇在一个没关上的标签里：改一个字整篇重新解析。
    let unclosed = |index: usize| match index {
        0 => format!("<div align=\"center\">\n\n{SECTION}"),
        _ => SECTION.to_owned(),
    };
    type Section = dyn Fn(usize) -> String;
    let cases: [(usize, bool, &str, &Section); 9] = [
        (200, false, "没有图", &plain),
        (2048, false, "没有图", &plain),
        (2048, false, "每节一张图", &illustrated),
        (2048, false, "全是 HTML", &html),
        (200, true, "没有图", &plain),
        (2048, true, "没有图", &plain),
        (2048, true, "每节一张图", &illustrated),
        (2048, true, "全是 HTML", &html),
        (200, true, "整篇在一个标签里", &unclosed),
    ];
    for (kib, editing, what, section) in cases {
        let sections = (kib << 10) / section(1).len();
        let source: String = (0..sections).map(section).collect();
        let page = if editing { "编辑器" } else { "只读" };
        print!("== {kib} KB，{page}，{what}，");
        let mut bench = Bench::opening(&source, editing);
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
        bench.click(middle);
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

/// 两兆的一篇整个收在一处折叠里：点开、收起。
#[test]
#[ignore = "量的时候手动跑"]
fn fold_costs() {
    let sections = (2048 << 10) / SECTION.len();
    let source = format!(
        "<details>\n<summary>All of it</summary>\n\n{}</details>\n\nEnd\n",
        SECTION.repeat(sections)
    );
    let mut bench = Bench::opening(&source, false);
    report("第一次显示", bench.settle());
    for what in ["展开", "收起", "再展开"] {
        let handled = bench.click((60.0, 26.0));
        println!("{what}处理 {:.2} ms", handled.as_secs_f64() * 1000.0);
        report(what, bench.settle());
    }
}
