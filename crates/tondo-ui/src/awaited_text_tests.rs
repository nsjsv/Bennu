//! 要等一会儿才写得全的字（文件多大、什么时候改的）：头一次写出来是淡进来的；又说没读全时照原来写着的留着；换了字
//! 是化过去的。

use tondo::Application;

use super::harness::Harness;
use crate::{awaited, column, details, App, Column, Element, WindowId, MAIN_WINDOW};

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

/// 表里的各列：标题、写着什么、读到了没有。
struct Table(Vec<(&'static str, &'static str, bool)>);

impl App for Table {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let columns = self.0.iter().map(|(title, ..)| Column::new(*title, 60.0));
        details(1, 28.0, columns.collect(), |table: &Self, _, column| {
            let (_, written, read) = table.0[column];
            awaited(written, read).into()
        })
        .into()
    }
}

/// 中间插进来、还没读到的一列先空着，不接着写原来在那个位置上的那一列的字。
#[test]
fn a_column_put_in_between_does_not_say_what_the_next_one_says() {
    let (name, mode) = (("名称", "a.txt", true), ("权限", "rw-r--r--", true));
    let mut harness = Harness::new(Table(vec![name, mode]), WIDTH, HEIGHT);
    harness.settle();
    harness.change(|table| table.0.insert(1, ("所有者", "", false)));
    harness.settle();
    let tree = harness.runtime.accessibility_tree(MAIN_WINDOW);
    let modes = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.label() == Some(mode.1));
    assert_eq!(modes.count(), 1);
}
