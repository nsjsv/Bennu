//! 列表里的树（文件夹在原地展开）：缩进、点箭头展开收起、左右键、展开很大的文件夹只生成看得见的。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use std::cell::Cell;

use tondo::{InputEvent, Key, KeyInput, Modifiers};

use super::harness::Harness;
use crate::{details, list, text, App, Branch, Column, Element, Fold, Selection, WindowId};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 200;
const ROW: f64 = 24.0;
/// 每层缩进、箭头那一格多宽。
const INDENT: f64 = 18.0;
const TOGGLE: f64 = 18.0;
/// 详细列表的列头多高。
const HEADER: f64 = 30.0;

/// 压平的树：每行第几层、能不能展开、名字；展开时把子项插在后面。
struct Folders {
    rows: Vec<(usize, Fold, String)>,
    selection: Selection,
    /// 生成过几行内容：展开很大的文件夹也只生成看得见的。
    built: Cell<usize>,
}

impl Folders {
    fn toggle(&mut self, index: usize) {
        let (depth, fold, name) = self.rows[index].clone();
        match fold {
            Fold::Closed => {
                let count = if name == "大" { 50_000 } else { 3 };
                let children =
                    (0..count).map(|child| (depth + 1, Fold::Leaf, format!("{name}{child}")));
                self.rows.splice(index + 1..index + 1, children);
                self.rows[index].1 = Fold::Open;
            }
            Fold::Open => {
                let end = (index + 1..self.rows.len())
                    .find(|&row| self.rows[row].0 <= depth)
                    .unwrap_or(self.rows.len());
                self.rows.drain(index + 1..end);
                self.rows[index].1 = Fold::Closed;
            }
            Fold::Leaf => {}
        }
    }
}

impl App for Folders {
    fn view(&self, _window: WindowId) -> Element<Self> {
        list(self.rows.len(), ROW as f32, |app: &Folders, index| {
            app.built.set(app.built.get() + 1);
            text(app.rows[index].2.clone()).into()
        })
        .outline(
            |app: &Folders, index| {
                let (depth, fold, _) = app.rows[index];
                Branch { depth, fold }
            },
            Folders::toggle,
        )
        .selection(self.selection.clone())
        .on_select(|app: &mut Folders, selection| app.selection = selection)
        .into()
    }
}

fn folders() -> Harness<Folders> {
    let rows = [
        ("文档", Fold::Closed),
        ("说明", Fold::Leaf),
        ("大", Fold::Closed),
    ]
    .into_iter()
    .map(|(name, fold)| (0, fold, name.to_owned()))
    .collect();
    let mut harness = Harness::new(
        Folders {
            rows,
            selection: Selection::default(),
            built: Cell::new(0),
        },
        WIDTH,
        HEIGHT,
    );
    harness.settle();
    harness
}

/// 第 `index` 行的中线。
fn middle(index: usize) -> f64 {
    ROW * index as f64 + ROW / 2.0
}

fn names(harness: &Harness<Folders>) -> Vec<&str> {
    harness
        .runtime
        .app()
        .rows
        .iter()
        .map(|(_, _, name)| name.as_str())
        .collect()
}

fn press(harness: &mut Harness<Folders>, key: Key) {
    harness.send(InputEvent::Key(KeyInput {
        key,
        text: None,
        modifiers: Modifiers::default(),
    }));
    harness.settle();
}

fn cursor(harness: &Harness<Folders>) -> Option<usize> {
    harness.runtime.app().selection.cursor()
}

#[test]
fn rows_indent_by_depth_and_the_chevron_toggles_without_selecting() {
    let mut harness = folders();
    assert_eq!(
        harness.bounds_at(40.0, middle(0)).x,
        TOGGLE as i32,
        "最外层：箭头后面就是内容"
    );
    harness.click(TOGGLE / 2.0, middle(0));
    harness.settle();
    assert_eq!(
        names(&harness),
        ["文档", "文档0", "文档1", "文档2", "说明", "大"]
    );
    assert!(
        harness.runtime.app().selection.is_empty(),
        "点箭头不选中这一行"
    );
    assert_eq!(
        harness.bounds_at(60.0, middle(1)).x,
        (INDENT + TOGGLE) as i32,
        "子项缩进一层"
    );
    // 叶子没有箭头：点在那里是点这一行。
    harness.click(INDENT + TOGGLE / 2.0, middle(1));
    harness.settle();
    assert_eq!(
        harness.runtime.app().selection.iter().collect::<Vec<_>>(),
        [1]
    );
    harness.click(TOGGLE / 2.0, middle(0));
    harness.settle();
    assert_eq!(names(&harness), ["文档", "说明", "大"]);
}

#[test]
fn right_expands_then_enters_and_left_goes_up_then_collapses() {
    let mut harness = folders();
    harness.click(60.0, middle(0));
    harness.settle();
    press(&mut harness, Key::Right);
    assert_eq!(names(&harness).len(), 6, "收着的展开");
    assert_eq!(cursor(&harness), Some(0));
    press(&mut harness, Key::Right);
    assert_eq!(cursor(&harness), Some(1), "展开着的走到第一个子项");
    press(&mut harness, Key::Down);
    press(&mut harness, Key::Left);
    assert_eq!(cursor(&harness), Some(0), "子项回到上一层");
    press(&mut harness, Key::Left);
    assert_eq!(names(&harness), ["文档", "说明", "大"], "展开着的收起");
    press(&mut harness, Key::Left);
    assert_eq!(cursor(&harness), Some(0), "最外层没有上一层，不动");
}

#[test]
fn opening_a_huge_folder_builds_only_the_visible_rows() {
    let mut harness = folders();
    harness.runtime.app().built.set(0);
    harness.click(TOGGLE / 2.0, middle(2));
    harness.settle();
    assert_eq!(names(&harness).len(), 3 + 50_000);
    let rows = (f64::from(HEIGHT) / ROW).ceil() as usize;
    assert!(
        harness.runtime.app().built.get() <= 2 * rows,
        "生成了 {} 行",
        harness.runtime.app().built.get()
    );
}

/// 详细列表里箭头跟着说了 `.branches()` 的那一列：名称挪到第二列，点它前面的箭头照样展开，第一列前面没有。
#[test]
fn the_arrow_stays_with_the_column_that_branches() {
    struct Dated(Folders);
    impl App for Dated {
        fn view(&self, _window: WindowId) -> Element<Self> {
            let columns = vec![
                Column::new("时间", 100.0),
                Column::new("名称", 150.0).branches(),
            ];
            details(
                self.0.rows.len(),
                ROW as f32,
                columns,
                |app: &Dated, index, _| text(app.0.rows[index].2.clone()).into(),
            )
            .outline(
                |app: &Dated, index| {
                    let (depth, fold, _) = app.0.rows[index];
                    Branch { depth, fold }
                },
                |app: &mut Dated, index| app.0.toggle(index),
            )
            .into()
        }
    }
    let folders = Folders {
        rows: vec![(0, Fold::Closed, "文档".to_owned())],
        selection: Selection::default(),
        built: Cell::new(0),
    };
    let mut harness = Harness::new(Dated(folders), WIDTH, HEIGHT);
    harness.settle();
    let row = HEADER + ROW / 2.0;
    harness.click(9.0, row);
    harness.settle();
    assert_eq!(harness.runtime.app().0.rows.len(), 1);
    harness.click(109.0, row);
    harness.settle();
    assert_eq!(harness.runtime.app().0.rows.len(), 4);
}
