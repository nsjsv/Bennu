//! 字停着看全的：省略了的、只写了短的，指针停半秒浮出全文。

use std::num::NonZeroUsize;

use tondo::{Application, InputEvent};

use super::harness::Harness;
use crate::{column, paragraph, text, App, Element, WindowId, MAIN_WINDOW};

const LONG: &str = "二〇二六年第四季度各地门店销售汇总（最终版）.xlsx";

struct Names;

impl App for Names {
    fn view(&self, _window: WindowId) -> Element<Self> {
        column![
            text(LONG).width(120).elide_middle().whole_when_cut(),
            text("短.txt").width(120).elide_middle().whole_when_cut(),
            text("昨天 21:00").whole("2026年12月31日 21:00"),
            text(LONG).width(120),
            paragraph(LONG)
                .width(120)
                .max_lines(NonZeroUsize::MIN)
                .whole_when_cut(),
            text(LONG.repeat(6)).width(120).whole_when_cut(),
        ]
        .gap(20.0)
        .padding(16)
        .into()
    }
}

fn row(harness: &Harness<Names>, index: usize) -> crate::tree::NodeId {
    let tree = harness.tree();
    let root = tree.hit(crate::tree::Surface::Window, 1.0, 1.0)[0];
    tree.children(root)[index]
}

fn bubbles(harness: &Harness<Names>, index: usize) -> usize {
    harness.tree().children(row(harness, index)).len()
}

/// 停在第 `index` 行字上，等够时候。
fn rest_on(harness: &mut Harness<Names>, index: usize) {
    let bounds = harness.tree().bounds(row(harness, index));
    harness.send(InputEvent::PointerMoved {
        x: f64::from(bounds.x) + 8.0,
        y: f64::from(bounds.y) + f64::from(bounds.height) / 2.0,
    });
    harness.settle();
    if harness.runtime.next_wakeup(MAIN_WINDOW).is_some() {
        assert_eq!(bubbles(harness, index), 0, "没停够不出");
        harness.wait_for_wakeup();
        harness.settle();
    }
}

#[test]
fn resting_on_text_that_was_cut_or_shortened_shows_all_of_it() {
    let mut harness = Harness::new(Names, 900, 400);
    harness.settle();
    for (index, shown) in [(0, 1), (1, 0), (2, 1), (3, 0), (4, 1), (5, 1)] {
        rest_on(&mut harness, index);
        assert_eq!(bubbles(&harness, index), shown, "第 {index} 行");
        harness.send(InputEvent::PointerMoved { x: 880.0, y: 390.0 });
        harness.settle();
        assert_eq!(bubbles(&harness, index), 0, "走开了收起，第 {index} 行");
        assert!(harness.runtime.next_wakeup(MAIN_WINDOW).is_none());
    }
}

/// 很长的折成几行，不伸出窗口、也不拉成一条。
#[test]
fn a_very_long_name_wraps_inside_its_bubble() {
    let mut harness = Harness::new(Names, 900, 400);
    harness.settle();
    rest_on(&mut harness, 0);
    let bubble = |harness: &Harness<Names>, index| {
        let tree = harness.tree();
        tree.bounds(tree.children(row(harness, index))[0])
    };
    let short = bubble(&harness, 0);
    rest_on(&mut harness, 5);
    let long = bubble(&harness, 5);
    assert!(long.width <= 460, "{long:?}");
    assert!(long.height >= 2 * short.height, "{short:?} → {long:?}");
}
