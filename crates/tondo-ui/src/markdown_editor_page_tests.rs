//! 整张纸都归编辑器：字下面、四边留出来的空白点得着、拖得着。

use tondo::{Application, Size};

use super::{caret, moved, point_in, pointer, pressed, released, selected, source, typed, writer};
use crate::markdown::MarkdownEditor;
use crate::MAIN_WINDOW;

#[test]
fn a_click_on_the_empty_page_below_puts_the_caret_at_the_very_end() {
    for article in ["", "# Title", "# Title\n", "One\n\nTwo **bold**\n\n"] {
        let mut harness = writer(article);
        harness.click(30.0, 290.0);
        harness.settle();
        assert_eq!(caret(&harness), article.len(), "{article:?}");
        typed(&mut harness, "x");
        assert_eq!(source(&harness), format!("{article}x"));
    }
}

#[test]
fn the_margins_belong_to_the_words_beside_them() {
    let mut harness = writer("One\n\nTwo\n\nThree");
    let (x, y) = point_in(&mut harness, 1, 0.0);
    harness.click(x - 12.0, y);
    assert_eq!(caret(&harness), 5, "左边的空白：那一行开头");
    harness.click(400.0, y);
    assert_eq!(caret(&harness), 8, "右边：那一行末尾");
}

#[test]
fn dragging_up_from_the_empty_page_selects_from_the_end() {
    let mut harness = writer("One\n\nTwo\n\nThree");
    let (x, y) = point_in(&mut harness, 1, 0.0);
    pointer(&mut harness, pressed, (200.0, 280.0));
    pointer(&mut harness, moved, (x, y));
    pointer(&mut harness, released, (x, y));
    assert_eq!(selected(&harness), "Two\n\nThree");
}

#[test]
fn a_short_page_fills_the_window_without_anything_to_scroll() {
    let mut harness = writer("One");
    let page = |harness: &super::Harness<super::Writer>| {
        harness
            .runtime
            .bounds_of::<MarkdownEditor<super::Writer>>(MAIN_WINDOW)[0]
    };
    let short = page(&harness);
    assert_eq!((short.y, short.height), (0, 300));
    harness.wheel(100.0, 100.0, 3.0);
    harness.settle();
    assert_eq!(page(&harness), short);
    let lower = Size {
        width: 420,
        height: 200,
    };
    harness.runtime.configure(MAIN_WINDOW, lower, 1.0);
    harness.resize(lower.width, lower.height);
    harness.settle();
    assert_eq!(page(&harness).height, 200, "窗口矮了跟着矮");
}
