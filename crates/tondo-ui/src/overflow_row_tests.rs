//! 连成一组的按钮（[`crate::OverflowRow::grouped`]）：底和输入框一样高，按钮在里面矮一截；底跟着组变，组没变时
//! 应用再描述一遍不重画。

use tondo::MAIN_WINDOW;

use super::harness::Harness;
use crate::{
    icon, icon_button, overflow_row, space, App, Element, Icon, IconButton, WindowId, Yields,
};

#[derive(Default)]
struct Bar {
    split: bool,
}

impl App for Bar {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let button = || {
            let button = icon_button(Icon::Plus).on_press(|_: &mut Bar| {});
            (button.into(), Yields::Folds)
        };
        let between = match self.split {
            true => space(1.0, 16.0),
            false => space(0.0, 0.0),
        };
        let items = vec![
            button(),
            button(),
            (between.into(), Yields::Never),
            button(),
        ];
        overflow_row(items, icon(Icon::Plus), |_, _| Vec::new())
            .gap(8.0)
            .grouped(vec![true, true, !self.split, true])
            .into()
    }
}

#[test]
fn grouped_buttons_sit_inside_a_ground_that_follows_the_group() {
    let mut harness = Harness::new(Bar::default(), 200, 60);
    harness.settle();
    let lefts = |harness: &Harness<Bar>| -> Vec<(i32, i32)> {
        let buttons = harness.runtime.bounds_of::<IconButton<Bar>>(MAIN_WINDOW);
        buttons.iter().map(|each| (each.x, each.height)).collect()
    };
    assert_eq!(lefts(&harness), [(3, 34), (41, 34), (79, 34)]);

    // 隔开以后是两块底：要重画的地方少报了，这一帧就和从头画的对不上。
    harness.change(|bar| bar.split = true);
    harness.settle();
    assert_eq!(lefts(&harness), [(3, 34), (41, 34), (100, 34)]);

    harness.change(|_| {});
    assert!(harness.frame().is_empty(), "组没变，再描述一遍什么都不画");
}
