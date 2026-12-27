//! 能套的那组：拖着一项停在别的项中间是放到它下面，停在小标题上是回到最上层，停在缝上才是换先后；拖着时别的项不让位。
//! 每一帧照样核对两条不变量（见 [`super::harness`]）。

use tondo::{InputEvent, PointerButton};

use super::harness::Harness;
use crate::{nav, nav_entry, nav_sizes, App, Element, Icon, NavEntry, WindowId};

const WIDTH: u32 = 240;
const TOP: f64 = nav_sizes::TOP as f64;
const CAPTION: f64 = nav_sizes::CAPTION_HEIGHT as f64;
const HALF: f64 = nav_sizes::ROW_HEIGHT as f64 / 2.0;
/// 一行加行间。
const STEP: f64 = 2.0 * HALF + nav_sizes::ROW_GAP as f64;

/// 甲、乙（下面有丙）、丁；丁谁的下面都放不进。
#[derive(Clone, Default)]
struct Side {
    chosen: &'static str,
    nested: Vec<(&'static str, Option<&'static str>)>,
    arranged: Vec<Vec<&'static str>>,
}

impl App for Side {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let entries = [("甲", 0), ("乙", 0), ("丙", 1), ("丁", 0)];
        nav(self.chosen)
            .section(
                "标签",
                entries.map(|(name, depth)| -> NavEntry<Self, _> {
                    nav_entry(name, Icon::Home, name).depth(depth)
                }),
            )
            .section_entries([nav_entry("全部", Icon::ChevronRight, "全部").fixed()])
            .nests(
                |_: &Side, dragged, above| {
                    *dragged != "丁"
                        && above.is_none_or(|above| *above != "全部")
                        && (above.is_some() || *dragged == "丙")
                },
                |app: &mut Side, dragged, above| app.nested.push((dragged, above)),
            )
            .on_arrange(|app: &mut Side, _, names| app.arranged.push(names))
            .on_select(|app: &mut Side, name| app.chosen = name)
            .width(WIDTH as f32)
            .into()
    }
}

/// 第 `row` 项的中间；0 是第一项。
fn middle(row: usize) -> f64 {
    TOP + CAPTION + row as f64 * STEP + HALF
}

/// 第 `row` 项上面那道缝。
fn seam(row: usize) -> f64 {
    middle(row) - STEP / 2.0
}

fn drag(from: f64, to: f64) -> Side {
    let mut harness = Harness::new(Side::default(), WIDTH, 300);
    harness.settle();
    let button = PointerButton::Primary;
    harness.point_at(None, 60.0, from);
    harness.send(InputEvent::PointerPressed {
        x: 60.0,
        y: from,
        button,
    });
    for step in 1..=6 {
        harness.point_at(None, 60.0, from + (to - from) * f64::from(step) / 6.0);
        harness.frames(2);
    }
    harness.send(InputEvent::PointerReleased {
        x: 60.0,
        y: to,
        button,
    });
    harness.settle();
    harness.runtime.app().clone()
}

#[test]
fn an_item_let_go_on_the_middle_of_another_goes_under_it() {
    let side = drag(middle(0), middle(1));
    assert_eq!(side.nested, [("甲", Some("乙"))]);
    assert!(side.arranged.is_empty());
    // 别人下面的一项上也行。
    assert_eq!(drag(middle(0), middle(2)).nested, [("甲", Some("丙"))]);
}

#[test]
fn an_item_let_go_on_the_caption_comes_back_to_the_top_level() {
    let caption = TOP + CAPTION / 2.0;
    assert_eq!(drag(middle(2), caption).nested, [("丙", None)]);
    assert!(drag(middle(0), caption).nested.is_empty(), "本来就在最上层");
}

#[test]
fn an_item_let_go_between_two_of_its_level_changes_the_order() {
    let side = drag(middle(0), seam(3));
    assert_eq!(side.arranged, [["乙", "甲", "丁"]]);
    assert!(side.nested.is_empty());
}

/// 不许放的、放回原处的、别的层的缝，松手什么都不变。
#[test]
fn an_item_let_go_where_it_cannot_land_goes_back() {
    for (from, to) in [
        (middle(3), middle(0)),
        (middle(0), seam(1)),
        (middle(1), middle(2)),
    ] {
        let side = drag(from, to);
        assert!(side.nested.is_empty() && side.arranged.is_empty());
    }
}

/// 固定的那一行（第 4 项）自己拖不起来，别的也拖不到它下面去；点它照样选。
#[test]
fn a_fixed_item_stays_last_and_cannot_be_dragged() {
    for (from, to) in [(middle(4), seam(0)), (middle(0), middle(4) + STEP / 2.0)] {
        let side = drag(from, to);
        assert!(side.nested.is_empty() && side.arranged.is_empty());
    }
    assert_eq!(drag(middle(4), middle(4)).chosen, "全部");
}
