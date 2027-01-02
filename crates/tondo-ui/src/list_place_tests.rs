//! 应用拿着列表滚到了哪（[`crate::List::place`]）：换了一份新的列表，照它停在原来的地方。每一帧照样核对两条不变量
//! （见 [`super::harness`]）。

use tondo::accesskit::Role;
use tondo::Application;

use super::harness::Harness;
use crate::{grid, list, text, App, Element, ListPlace, Selection, WindowId, MAIN_WINDOW};

const WIDTH: u32 = 360;
const HEIGHT: u32 = 300;
const ALL: usize = 200;

struct Folder {
    /// 列出来的头几个；没列全时后面还有。
    count: usize,
    place: ListPlace,
    selection: Selection,
    /// 排成网格（一行只放得下一格）。
    grid: bool,
}

impl App for Folder {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let file = |_: &Folder, index| text(format!("文件 {index}")).into();
        let items = match self.grid {
            true => grid(self.count, (WIDTH as f32, 28.0), file),
            false => list(self.count, 28.0, file),
        };
        let items = items
            .selection(self.selection.clone())
            .on_select(|app: &mut Folder, selection| app.selection = selection)
            .place(&self.place);
        match self.count {
            ALL => items.complete().into(),
            _ => items.into(),
        }
    }
}

/// 换来的一份新列表，头一次排就有 `count` 个。
fn come_back(place: &ListPlace, selection: Selection, count: usize) -> Harness<Folder> {
    let folder = Folder {
        count,
        place: place.clone(),
        selection,
        grid: false,
    };
    let mut harness = Harness::new(folder, WIDTH, HEIGHT);
    harness.settle();
    harness
}

/// 选着 `selection`，再滚开，离开时画着的是哪几个。
fn left_at(selection: Selection) -> (ListPlace, Vec<(usize, i64)>) {
    let place = ListPlace::default();
    let mut harness = come_back(&place, selection, ALL);
    harness.wheel(100.0, 100.0, 12.0);
    harness.settle();
    let left = shown(&mut harness);
    assert!(left[0].0 > 5, "滚开了：{left:?}");
    (place, left)
}

/// 画着的各项是第几个、在多高。
fn shown(harness: &mut Harness<Folder>) -> Vec<(usize, i64)> {
    let tree = harness.runtime.accessibility_tree(MAIN_WINDOW);
    let items = tree.nodes.iter().map(|(_, node)| node);
    items
        .filter(|node| node.role() == Role::ListBoxOption)
        .filter_map(|node| Some((node.position_in_set()?, node.bounds()?.y0.round() as i64)))
        .collect()
}

/// 大文件夹一批批读出来：头一批不够长，停不到那里，来齐了还是停在那里。
#[test]
fn a_list_that_comes_in_batches_still_stops_where_it_was() {
    for selection in [
        Selection::default(),
        Selection::only(1),
        Selection::only(60),
    ] {
        let (place, left) = left_at(selection.clone());
        let mut harness = come_back(&place, Selection::default(), 15);
        for count in [40, ALL] {
            harness.change(|folder| folder.count = count);
            harness.settle();
        }
        assert_eq!(shown(&mut harness), left);

        // 选中的那一项跟着它那一批才来。
        let (place, left) = left_at(selection.clone());
        let mut harness = come_back(&place, Selection::default(), 1);
        harness.change(|folder| {
            folder.count = ALL;
            folder.selection = selection;
        });
        harness.settle();
        assert_eq!(shown(&mut harness), left);
    }
}

/// 没来齐时人已经滚开了，就不再拽过去。
#[test]
fn scrolling_before_the_rest_comes_in_is_not_undone() {
    let (place, left) = left_at(Selection::default());
    let mut harness = come_back(&place, Selection::default(), 15);
    harness.wheel(100.0, 100.0, -1000.0);
    harness.settle();
    let top = shown(&mut harness);
    harness.change(|folder| folder.count = ALL);
    harness.settle();
    let now = shown(&mut harness);
    assert_ne!(now, left);
    assert_eq!((now[0].0, now[0].1), (top[0].0, top[0].1));
}

/// 选中的还是离开时那一个：它滚在外面也停在原来的地方。新挑的才滚过去露出来。
#[test]
fn only_another_choice_pulls_the_list_away_from_where_it_was() {
    let (place, left) = left_at(Selection::only(1));
    let mut harness = come_back(&place, Selection::only(1), ALL);
    assert_eq!(shown(&mut harness), left);

    // 第几个从 1 数起。
    let mut harness = come_back(&place, Selection::only(3), ALL);
    assert_eq!(shown(&mut harness)[0], (4, 0));

    // 碰巧又挑了同一项。
    let (place, _) = left_at(Selection::only(1));
    place.show_choice();
    let mut harness = come_back(&place, Selection::only(1), ALL);
    assert_eq!(shown(&mut harness)[0], (2, 0));
}

/// 换了一种看法再回来：原来滚到的地方不算数，从顶上看起，选中的露出来。
#[test]
fn another_look_does_not_stop_where_the_last_one_was() {
    for (selection, top) in [
        (Selection::default(), (1, 0)),
        // 第 61 项贴着底边。
        (Selection::only(60), (51, -8)),
    ] {
        let (place, _) = left_at(selection.clone());
        let folder = Folder {
            count: ALL,
            place,
            selection,
            grid: true,
        };
        let mut harness = Harness::new(folder, WIDTH, HEIGHT);
        harness.settle();
        assert_eq!(shown(&mut harness)[0], top);
    }
}
