//! 要等一会儿才写得全的字（文件多大、什么时候改的）：头一次写出来是淡进来的；又说没读全时照原来写着的留着；换了字
//! 是化过去的。

use super::harness::Harness;
use crate::{awaited, column, App, Element, WindowId};

const WIDTH: u32 = 240;
const HEIGHT: u32 = 60;

struct Cell {
    written: &'static str,
    read: bool,
}

impl App for Cell {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![awaited(self.written, self.read)].padding(20).into()
    }
}

/// 一共画了多少墨：字越浓越多。
fn ink(harness: &Harness<Cell>) -> u64 {
    let inside =
        (10..HEIGHT as i32 - 10).flat_map(|y| (10..WIDTH as i32 - 10).map(move |x| (x, y)));
    let paper = u64::from(harness.pixel(12, 12)[0]);
    let apart = |(x, y)| paper.abs_diff(u64::from(harness.pixel(x, y)[0]));
    inside.map(apart).sum()
}

fn say(harness: &mut Harness<Cell>, written: &'static str, read: bool) {
    harness.change(|cell| *cell = Cell { written, read });
}

#[test]
fn what_was_awaited_fades_in_and_stays_while_it_is_read_again() {
    let mut harness = Harness::new(
        Cell {
            written: "",
            read: false,
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    assert_eq!(ink(&harness), 0);

    say(&mut harness, "38.0 KiB", true);
    harness.frame();
    let first = ink(&harness);
    harness.settle();
    let whole = ink(&harness);
    assert!(first < whole / 2, "一下就写满了：{first} / {whole}");

    say(&mut harness, "", false);
    harness.frame();
    assert_eq!(ink(&harness), whole, "重读一遍时照原来写着的");
    harness.settle();
    assert_eq!(ink(&harness), whole);

    say(&mut harness, "38.0 KiB", true);
    harness.frame();
    assert_eq!(ink(&harness), whole, "读到的没变就不动");
}

/// 化到一半时两行都看得见，哪一行都不满。
#[test]
fn another_reading_crossfades_with_the_one_before() {
    let (old, new) = ("PDF", "PDF 文档 · 38.0 KiB");
    let mut harness = Harness::new(
        Cell {
            written: old,
            read: false,
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    let before = ink(&harness);
    say(&mut harness, new, true);
    let mut seen = Vec::new();
    for _ in 0..30 {
        harness.frame();
        seen.push(ink(&harness));
    }
    harness.settle();
    let after = ink(&harness);
    assert!(before < after);
    let between = seen.iter().filter(|ink| (before + 1..after).contains(ink));
    assert!(between.count() >= 3, "{before} → {seen:?} → {after}");
}
