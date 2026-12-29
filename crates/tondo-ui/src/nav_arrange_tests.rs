//! 侧栏里按住拖着换先后：一项在它那一组里换，下一层跟着上一层，按住小标题拖的是整组；没挪开就松手是选了它；
//! 选中块跟着选中的那一项。没挂上的项画得淡。每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::{nav, nav_entry, nav_sizes, App, Element, Icon, NavEntry, Presence, WindowId};

const WIDTH: u32 = 240;
const TOP: f64 = nav_sizes::TOP as f64;
const CAPTION: f64 = nav_sizes::CAPTION_HEIGHT as f64;
const HALF: f64 = nav_sizes::ROW_HEIGHT as f64 / 2.0;
/// 一行加行间。
const STEP: f64 = 2.0 * HALF + nav_sizes::ROW_GAP as f64;
const GROUP_GAP: f64 = nav_sizes::GROUP_GAP as f64;

/// 「位置」两项、「标签」三项（乙下面有丙）、「设备」一项。
struct Side {
    place: &'static str,
    sections: Vec<(&'static str, Vec<(&'static str, usize)>)>,
    away: bool,
}

impl App for Side {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let mut side = nav(self.place);
        for (caption, entries) in &self.sections {
            side = side.section(
                *caption,
                entries.iter().map(|(name, depth)| -> NavEntry<Self, _> {
                    let presence = match self.away && *name == "U 盘" {
                        true => Presence::Away,
                        false => Presence::Here,
                    };
                    nav_entry(*name, Icon::Home, *name)
                        .depth(*depth)
                        .presence(presence)
                }),
            );
        }
        side.on_select(|app: &mut Side, place| app.place = place)
            .on_arrange_sections(|app: &mut Side, order| {
                app.sections = order
                    .into_iter()
                    .map(|index| app.sections[index].clone())
                    .collect();
            })
            .on_arrange(|app: &mut Side, section, names: Vec<&str>| {
                let entries = &mut app.sections[section].1;
                let block = |name: &str| {
                    let start = entries.iter().position(|(each, _)| *each == name).unwrap();
                    let depth = entries[start].1;
                    let below = entries[start + 1..]
                        .iter()
                        .take_while(|(_, each)| *each > depth)
                        .count();
                    entries[start..=start + below].to_vec()
                };
                *entries = names.into_iter().flat_map(block).collect();
            })
            .width(WIDTH as f32)
            .into()
    }
}

fn side() -> Harness<Side> {
    let mut harness = Harness::new(
        Side {
            place: "主目录",
            sections: vec![
                ("", vec![("主目录", 0), ("下载", 0)]),
                ("标签", vec![("甲", 0), ("乙", 0), ("丙", 1)]),
                ("设备", vec![("U 盘", 0)]),
            ],
            away: false,
        },
        WIDTH,
        420,
    );
    harness.settle();
    harness
}

/// 第一组第 `index` 项、第二组小标题、第二组第 `index` 项、第三组小标题的中间。
fn place(index: usize) -> f64 {
    TOP + index as f64 * STEP + HALF
}

fn tags() -> f64 {
    TOP + 2.0 * STEP + GROUP_GAP + CAPTION / 2.0
}

fn tag(index: usize) -> f64 {
    tags() + CAPTION / 2.0 + index as f64 * STEP + HALF
}

fn devices() -> f64 {
    tags() + CAPTION / 2.0 + 3.0 * STEP + GROUP_GAP + CAPTION / 2.0
}

fn press(harness: &mut Harness<Side>, y: f64) {
    harness.point_at(None, 60.0, y);
    harness.send(InputEvent::PointerPressed {
        x: 60.0,
        y,
        button: PointerButton::Primary,
    });
}

fn release(harness: &mut Harness<Side>, y: f64) {
    harness.send(InputEvent::PointerReleased {
        x: 60.0,
        y,
        button: PointerButton::Primary,
    });
}

/// 在 `from` 按住，一段段拖到 `to` 松手，等停稳。
fn drag(harness: &mut Harness<Side>, from: f64, to: f64) {
    press(harness, from);
    for step in 1..=6 {
        harness.point_at(None, 60.0, from + (to - from) * f64::from(step) / 6.0);
        harness.frames(2);
    }
    release(harness, to);
    harness.settle();
}

fn names(harness: &Harness<Side>, section: usize) -> Vec<&'static str> {
    let entries = &harness.runtime.app().sections[section].1;
    entries.iter().map(|(name, _)| *name).collect()
}

#[test]
fn an_item_is_chosen_when_let_go_without_moving_and_arranged_when_dragged() {
    let mut harness = side();
    press(&mut harness, place(1));
    harness.settle();
    assert_eq!(harness.runtime.app().place, "主目录", "按下还没选");
    // 点的时候手带着动了一点。
    harness.point_at(None, 63.0, place(1) + 5.0);
    release(&mut harness, place(1) + 5.0);
    harness.settle();
    assert_eq!(harness.runtime.app().place, "下载");

    drag(&mut harness, place(0), place(1));
    assert_eq!(names(&harness, 0), ["下载", "主目录"]);
    assert_eq!(harness.runtime.app().place, "下载", "拖着换位置不选它");
}

#[test]
fn a_dragged_item_stays_in_its_group() {
    let mut harness = side();
    drag(&mut harness, place(0), devices() + 100.0);
    assert_eq!(names(&harness, 0), ["下载", "主目录"]);
    assert_eq!(names(&harness, 1), ["甲", "乙", "丙"]);
}

#[test]
fn the_levels_below_follow_the_item_they_belong_to() {
    let mut harness = side();
    drag(&mut harness, tag(1), tag(0) - 10.0);
    assert_eq!(names(&harness, 1), ["乙", "丙", "甲"]);
    // 只有丙一个在乙下面：没有能和它换的。
    drag(&mut harness, tag(1), tag(2) + 30.0);
    assert_eq!(names(&harness, 1), ["乙", "丙", "甲"]);
}

#[test]
fn a_whole_group_moves_by_its_caption() {
    let mut harness = side();
    let captions = |harness: &Harness<Side>| -> Vec<&str> {
        let sections = &harness.runtime.app().sections;
        sections.iter().map(|(caption, _)| *caption).collect()
    };
    drag(&mut harness, devices(), 5.0);
    assert_eq!(captions(&harness), ["设备", "", "标签"]);
    // 没有小标题的组自己拖不起来：按在它的项上拖的是那一项。
    harness.click(60.0, TOP + CAPTION + HALF);
    harness.settle();
    assert_eq!(harness.runtime.app().place, "U 盘", "点得到新位置上的项");
}

#[test]
fn an_item_that_is_not_mounted_looks_fainter() {
    let mut harness = side();
    // 名字、图标那一条里最亮的一点（深色底上的字）。
    let brightest = |harness: &Harness<Side>| {
        let y = devices() + CAPTION / 2.0 + HALF;
        (16..120)
            .flat_map(|x| (-10..10).map(move |dy| (x, y as i32 + dy)))
            .map(|(x, y)| harness.pixel(x, y)[1])
            .max()
            .unwrap()
    };
    let mounted = brightest(&harness);
    harness.change(|app| app.away = true);
    harness.settle();
    let away = brightest(&harness);
    assert!(away + 40 < mounted, "挂着 {mounted}，没挂 {away}");
}

#[test]
fn rows_added_while_others_are_moving_join_in() {
    let mut harness = side();
    // 选中块正在滑，插上了一块盘，下一步动画先走、后排版。
    harness.change(|app| app.place = "丙");
    harness.frames(2);
    harness.change(|app| app.sections[2].1.push(("移动硬盘", 0)));
    harness.frames(2);
    harness.settle();
    harness.click(60.0, devices() + CAPTION / 2.0 + STEP + HALF);
    harness.settle();
    assert_eq!(harness.runtime.app().place, "移动硬盘");
}

/// 拖到一半按 Esc：回到原来的位置，松手不换先后，也不算点了它。
#[test]
fn escape_puts_a_dragged_item_back() {
    let mut harness = side();
    let resting = harness.bounds_at(60.0, place(1));
    press(&mut harness, place(0));
    harness.point_at(None, 60.0, place(1) + 4.0);
    harness.settle();
    harness.escape();
    assert_eq!(harness.bounds_at(60.0, place(1)), resting);
    release(&mut harness, place(1));
    harness.settle();
    assert_eq!(names(&harness, 0), ["主目录", "下载"]);
    assert_eq!(harness.runtime.app().place, "主目录");
}
