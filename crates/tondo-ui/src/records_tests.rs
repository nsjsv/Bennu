//! 只读的大表：列对得齐、表头钉着、两边都能滚，而且只排看得见的那几格。

use std::sync::Arc;

use tondo::{
    Application, Axis, InputEvent, Key, KeyInput, Modifiers, Rect, ScrollDelta, MAIN_WINDOW,
};

use super::harness::Harness;
use crate::{records, App, Element, Records, WindowId};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 200;

struct Sheet(Arc<Records>);

impl App for Sheet {
    fn view(&self, _window: WindowId) -> Element<Self> {
        records(Arc::clone(&self.0))
    }
}

fn opened(rows: &[Vec<String>]) -> Harness<Sheet> {
    let mut harness = Harness::new(Sheet(Arc::new(Records::new(rows))), WIDTH, HEIGHT);
    harness.settle();
    harness
}

fn row(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|cell| (*cell).to_owned()).collect()
}

/// 几行几列，各写着自己是第几行第几列。
fn grid(rows: usize, columns: usize) -> Vec<Vec<String>> {
    let row = |row| (0..columns).map(move |column| format!("{row}:{column}"));
    (0..=rows).map(|index| row(index).collect()).collect()
}

/// 露着的各格写着什么、在哪。
fn cells(harness: &mut Harness<Sheet>) -> Vec<(String, Rect)> {
    let tree = harness.runtime.accessibility_tree(MAIN_WINDOW);
    let nodes = tree.nodes.iter().filter_map(|(_, node)| {
        let area = node.bounds()?;
        let edges = [area.x0, area.y0, area.x1, area.y1].map(|edge| edge as i32);
        let [left, top, right, bottom] = edges;
        Some((
            node.label()?.to_owned(),
            Rect::from_edges(left, top, right, bottom),
        ))
    });
    nodes.collect()
}

fn area_of(harness: &mut Harness<Sheet>, words: &str) -> Option<Rect> {
    let mut cells = cells(harness).into_iter();
    Some(cells.find(|(shown, _)| shown == words)?.1)
}

fn scroll(harness: &mut Harness<Sheet>, axis: Axis, steps: f64) {
    harness.send(InputEvent::Scroll {
        x: 40.0,
        y: 100.0,
        axis,
        delta: ScrollDelta::Steps(steps),
    });
    harness.settle();
}

#[test]
fn the_columns_line_up_and_a_short_row_leaves_the_rest_empty() {
    let mut harness = opened(&[
        row(&["name", "size"]),
        row(&["a-much-longer-name.txt"]),
        row(&["b", "", "extra"]),
    ]);
    let mut at = |words| area_of(&mut harness, words).unwrap_or_else(|| panic!("有 {words}"));
    let (name, long, short) = (at("name"), at("a-much-longer-name.txt"), at("b"));
    assert!(name.x == long.x && long.x == short.x);
    assert_eq!(name.width, long.width, "和最宽的那一格一样宽");
    assert_eq!(at("size").x, name.right(), "一列挨着一列");
    assert_eq!(at("extra").x, at("size").right(), "表头没写的列也有地方");
}

#[test]
fn the_header_stays_while_the_rows_scroll_and_goes_along_sideways() {
    let mut harness = opened(&grid(100, 20));
    let (corner, first) = (area_of(&mut harness, "0:1"), area_of(&mut harness, "1:1"));
    let (corner, first) = (corner.expect("表头"), first.expect("第一行"));

    scroll(&mut harness, Axis::Vertical, 1.0);
    assert_eq!(area_of(&mut harness, "0:1"), Some(corner), "表头钉着");
    assert_eq!(area_of(&mut harness, "1:1"), None, "第一行滚上去了");

    scroll(&mut harness, Axis::Vertical, -1.0);
    scroll(&mut harness, Axis::Horizontal, 0.5);
    let moved = area_of(&mut harness, "0:1").expect("还露着");
    assert_eq!(moved.x, corner.x - 30);
    assert_eq!(
        area_of(&mut harness, "1:1"),
        Some(first.translate(-30, 0)),
        "格子和表头一起横着走"
    );

    scroll(&mut harness, Axis::Vertical, 1000.0);
    scroll(&mut harness, Axis::Horizontal, 1000.0);
    let last = area_of(&mut harness, "100:19").expect("滚到头看得见最后一格");
    assert!(last.right() <= WIDTH as i32 && last.bottom() <= HEIGHT as i32);
}

/// 按一下，返回表头下面露着的头一格。
fn press(harness: &mut Harness<Sheet>, key: Key) -> String {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
    let mut shown = cells(harness).into_iter().map(|(words, _)| words);
    shown
        .find(|words| !words.starts_with("0:"))
        .expect("总有一行露着")
}

/// 点了表以后键盘归它：方向键挪一行、一点，翻页键一次一屏，Home、End 到头。
#[test]
fn the_keys_move_through_the_sheet_once_it_is_clicked() {
    let mut harness = opened(&grid(100, 20));
    assert_eq!(press(&mut harness, Key::Down), "1:0", "没点它以前不归它");

    harness.click(40.0, 100.0);
    assert_eq!(press(&mut harness, Key::Down), "2:0");
    assert_eq!(press(&mut harness, Key::Up), "1:0");
    let paged = press(&mut harness, Key::PageDown);
    let row: usize = paged.split(':').next().unwrap().parse().unwrap();
    assert!((3..8).contains(&row), "一屏五行多，翻过去还接得上：{paged}");
    assert_eq!(press(&mut harness, Key::PageUp), "1:0");
    press(&mut harness, Key::End);
    assert!(area_of(&mut harness, "100:0").is_some(), "到了最后一行");
    assert_eq!(press(&mut harness, Key::Home), "1:0");

    let before = area_of(&mut harness, "0:1").expect("表头").x;
    press(&mut harness, Key::Right);
    assert!(area_of(&mut harness, "0:1").expect("还露着").x < before);
    press(&mut harness, Key::Left);
    assert_eq!(area_of(&mut harness, "0:1").expect("表头").x, before);
}

#[test]
fn only_the_cells_in_sight_are_laid_out_however_big_the_sheet_is() {
    let mut small = opened(&grid(20, 20));
    let mut huge = opened(&grid(2_000, 300));
    assert!(cells(&mut huge).len() <= cells(&mut small).len());
    scroll(&mut huge, Axis::Vertical, 100.0);
    scroll(&mut huge, Axis::Horizontal, 100.0);
    assert!(cells(&mut huge).len() <= cells(&mut small).len() + 20);
}

#[test]
fn every_cell_fits_its_column_in_any_script() {
    let words = [
        "WWWWWWWW",
        "iiiiiiii",
        "合同（终稿）",
        "e\u{301}te\u{301}",
        "👩‍👩‍👧 family",
        "Ελλάδα",
        "مرحبا بالعالم",
    ];
    for words in words {
        let mut harness = opened(&[row(&["", "next"]), row(&[words, "x"])]);
        let area = area_of(&mut harness, words).expect("在第一列");
        let mut text = tondo::TextSystem::new();
        let size = crate::Theme::default().text.body;
        let line = text.line(words, size, tondo::FontWeight::Regular);
        assert!(
            line.width() <= area.width as f32 - 19.0,
            "{words}：字宽 {}，列宽 {}",
            line.width(),
            area.width
        );
    }
}

#[test]
fn a_long_cell_keeps_its_two_ends_on_one_line() {
    let long = format!("开头\n{}\t结尾", "字".repeat(5_000));
    let records = Records::new([[long.as_str()]]);
    let shown = records.row(0).next().expect("一格");
    assert!(shown.starts_with("开头 字") && shown.ends_with("字 结尾"));
    assert_eq!(shown.chars().count(), 129);
    assert!(shown.contains('…'));

    let kept = "一二三四".repeat(32);
    let records = Records::new([[kept.as_str()]]);
    assert_eq!(records.row(0).next(), Some(kept.as_str()), "放得下的不动");
}
