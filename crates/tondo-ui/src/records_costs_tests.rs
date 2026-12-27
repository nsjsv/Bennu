//! 很大的表花多少：打开、别处变了重新描述一遍、滚一下各要多久，内存涨多少。只在优化构建里手动跑：
//! `cargo test --profile fast -p tondo-ui records_costs -- --ignored --nocapture`。

use std::sync::Arc;
use std::time::{Duration, Instant};

use tondo::{
    Application, Axis, Canvas, Damage, FrameContext, InputEvent, ScrollDelta, Size, WindowRequests,
    MAIN_WINDOW,
};

use super::Runtime;
use crate::{records, App, Element, Records, WindowId};

const SIZE: Size = Size {
    width: 900,
    height: 1000,
};

struct Sheet(Arc<Records>);

impl App for Sheet {
    fn view(&self, _window: WindowId) -> Element<Self> {
        records(Arc::clone(&self.0))
    }
}

fn resident_mib() -> usize {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
    let pages: usize = statm.split(' ').nth(1).unwrap().parse().unwrap();
    pages * 4096 / (1 << 20)
}

struct Bench {
    runtime: Runtime<Sheet>,
    canvas: Canvas,
    now: Instant,
}

impl Bench {
    /// 画到停：最慢的一帧多久。
    fn settle(&mut self) -> Duration {
        let mut slowest = Duration::ZERO;
        while self.runtime.wants_frame(MAIN_WINDOW) {
            let frame = FrameContext {
                now: self.now,
                previous_frame: Duration::ZERO,
            };
            self.now += Duration::from_micros(16_667);
            let started = Instant::now();
            self.runtime
                .paint(MAIN_WINDOW, frame, &mut self.canvas, &mut Damage::default());
            slowest = slowest.max(started.elapsed());
        }
        slowest
    }
}

#[test]
#[ignore = "量的时候手动跑"]
fn records_costs() {
    for (name, rows, columns, words) in [
        ("平常", 500, 8, 2),
        ("多列", 500, 50, 2),
        ("很宽", 500, 500, 0),
        ("长字", 200, 5, 2_000),
    ] {
        let cell = |row, column| format!("{row} {column}{}", " word".repeat(words));
        let row = |row| (0..columns).map(move |column| cell(row, column));
        let started = Instant::now();
        let table = Arc::new(Records::new((0..=rows).map(row)));
        let built = started.elapsed();
        let before = resident_mib();
        let mut runtime = Runtime::new(Sheet(table));
        runtime.windows();
        runtime.configure(MAIN_WINDOW, SIZE, 1.0);
        let mut bench = Bench {
            runtime,
            canvas: Canvas::new(SIZE.width, SIZE.height),
            now: Instant::now(),
        };
        let opened = bench.settle();
        bench.runtime.common.view_stale = true;
        let again = bench.settle();
        let (x, y) = (400.0, 500.0);
        let mut requests = WindowRequests::default();
        bench.runtime.input(
            MAIN_WINDOW,
            InputEvent::PointerMoved { x, y },
            &mut requests,
        );
        let (axis, delta) = (Axis::Vertical, ScrollDelta::Steps(3.0));
        let wheel = InputEvent::Scroll { x, y, axis, delta };
        bench.runtime.input(MAIN_WINDOW, wheel, &mut requests);
        let scrolled = bench.settle();
        let grown = resident_mib() - before;
        println!("{name}：后台切 {built:.1?}，打开 {opened:.1?}，重新描述 {again:.1?}，滚动最慢一帧 {scrolled:.1?}，多占 {grown} MB");
    }
}
