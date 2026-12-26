//! 编辑器里拿鼠标的：拖选、拖着选中的字走、拖出窗口。

use tondo::{InputEvent, Key, Transfer};

use crate::markdown::MarkdownEditor;
use crate::MAIN_WINDOW;

use super::{
    caret, caret_point, ctrl, ctrl_key, focus, key, motion, moved, point_in, pointer, pressed,
    released, selected, shift_key, shown, source, writer, Writer,
};

#[test]
fn dragging_across_blocks_keeps_the_layout_still_until_release() {
    let mut harness = writer("First paragraph\n\nSecond paragraph\n\nThird paragraph");
    let (x, y) = point_in(&mut harness, 0, 20.0);
    let (_, below) = point_in(&mut harness, 2, 20.0);
    harness.send(InputEvent::PointerMoved { x, y });
    harness.send(InputEvent::PointerPressed {
        x,
        y,
        button: tondo::PointerButton::Primary,
    });
    harness.settle();
    harness.send(InputEvent::PointerMoved { x, y: below });
    harness.settle();
    assert_eq!(
        shown(&mut harness),
        ["First paragraph", "Second paragraph", "Third paragraph"],
        "拖着的时候按下的那块照原文、别的不变"
    );
    let dragged = selected(&harness);
    assert!(
        dragged.contains("paragraph\n\nSecond paragraph\n\nTh"),
        "{dragged:?}"
    );
    harness.send(InputEvent::PointerReleased {
        x,
        y: below,
        button: tondo::PointerButton::Primary,
    });
    harness.settle();
    assert_eq!(selected(&harness), dragged, "松开不改选中");
    assert!(caret(&harness) > 34, "光标在第三段：{}", caret(&harness));
}

#[test]
fn dragging_selected_text_moves_it_in_one_undo_step_and_the_letters_fly_there() {
    let mut harness = writer("one two three");
    focus(&mut harness);
    let end = caret_point(&mut harness, 13);
    let inside = caret_point(&mut harness, 6);
    ctrl_key(&mut harness, Key::Home);
    for _ in 0..4 {
        key(&mut harness, Key::Right);
    }
    for _ in 0..3 {
        shift_key(&mut harness, Key::Right);
    }
    assert_eq!(selected(&harness), "two");
    pointer(&mut harness, moved, inside);
    pointer(&mut harness, pressed, inside);
    pointer(&mut harness, moved, (inside.0 + 12.0, inside.1));
    pointer(&mut harness, moved, (end.0 + 2.0, end.1));
    assert_eq!(source(&harness), "one two three", "放下之前不改原文");
    harness.send(released(end.0 + 2.0, end.1));
    harness.frame();
    assert_eq!(source(&harness), "one  threetwo");
    assert_eq!(selected(&harness), "two", "挪过去的还选着");
    let probe = motion(&harness);
    let flying = probe
        .arrivals
        .iter()
        .map(|(_, _, _, sliding)| sliding)
        .sum::<usize>();
    assert!(flying >= 3, "挪的字从原来的地方飞过去：{probe:?}");
    assert_eq!(probe.ghosts.0, 0, "挪不是删：没有往下掉的字");
    harness.settle();
    ctrl(&mut harness, "z");
    assert_eq!(source(&harness), "one two three", "一步撤销回去");
}

#[test]
fn a_click_on_the_selection_without_dragging_places_the_caret_there() {
    let mut harness = writer("one two three");
    focus(&mut harness);
    let inside = caret_point(&mut harness, 5);
    ctrl(&mut harness, "a");
    pointer(&mut harness, moved, inside);
    pointer(&mut harness, pressed, inside);
    pointer(&mut harness, released, inside);
    assert_eq!(selected(&harness), "");
    assert_eq!(caret(&harness), 5);
}

#[test]
fn dragging_a_selection_to_the_bottom_edge_scrolls_the_page_and_keeps_selecting() {
    let source_text: String = (0..40)
        .map(|line| format!("Paragraph {line}\n\n"))
        .collect();
    let mut harness = writer(&source_text);
    focus(&mut harness);
    let top = harness
        .runtime
        .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0]
        .y;
    let start = caret_point(&mut harness, 2);
    pointer(&mut harness, moved, start);
    pointer(&mut harness, pressed, start);
    pointer(&mut harness, moved, (start.0, 296.0));
    let reached = selected(&harness).len();
    harness.frames(30);
    let scrolled = harness
        .runtime
        .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0]
        .y;
    assert!(scrolled < top - 50, "滚下去了：{top} → {scrolled}");
    assert!(selected(&harness).len() > reached, "选中跟着往下长");
    harness.send(released(start.0, 296.0));
    harness.settle();
    let after = harness
        .runtime
        .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0]
        .y;
    harness.frames(5);
    assert_eq!(
        harness
            .runtime
            .bounds_of::<MarkdownEditor<Writer>>(MAIN_WINDOW)[0]
            .y,
        after,
        "松开就停"
    );
}

#[test]
fn dragging_selected_text_out_of_the_window_hands_its_source_to_drag_and_drop() {
    let mut harness = writer("one **two** three");
    focus(&mut harness);
    let inside = caret_point(&mut harness, 8);
    ctrl_key(&mut harness, Key::Home);
    for _ in 0..4 {
        key(&mut harness, Key::Right);
    }
    for _ in 0..7 {
        shift_key(&mut harness, Key::Right);
    }
    assert_eq!(selected(&harness), "**two**");
    pointer(&mut harness, moved, inside);
    pointer(&mut harness, pressed, inside);
    pointer(&mut harness, moved, (inside.0 + 12.0, inside.1));
    let requests = harness.request(moved(inside.0, -20.0));
    let drag = requests.drag.expect("交给了拖放");
    assert_eq!(drag.transfer, Transfer::Text("**two**".into()));
    assert!(drag.image.is_some(), "跟着指针的是那几个字");
    assert_eq!(source(&harness), "one **two** three", "拖出去不删原文");
    // 又拖回来放在开头：还是挪。
    let offered = tondo::TransferKinds {
        text: true,
        ..tondo::TransferKinds::default()
    };
    let back = harness.request(InputEvent::DragEntered {
        x: 17.0,
        y: inside.1,
        offered,
        origin: tondo::DragOrigin::OtherApp,
    });
    assert!(back.accept_drop.is_some_and(|wanted| wanted.text));
    harness.send(InputEvent::Dropped {
        x: 17.0,
        y: inside.1,
        transfer: Ok(Transfer::Text("**two**".into())),
        origin: tondo::DragOrigin::OtherApp,
    });
    harness.settle();
    assert_eq!(source(&harness), "**two**one  three");
}

#[test]
fn text_selected_by_dragging_can_then_be_dragged_somewhere_else() {
    let original = "First paragraph here\n\nSecond paragraph here\n\nThird paragraph here\n\nFourth paragraph here\n\nFifth";
    let mut harness = writer(original);
    let (x, y) = point_in(&mut harness, 0, 20.0);
    let (_, second) = point_in(&mut harness, 1, 20.0);
    pointer(&mut harness, moved, (x, y));
    pointer(&mut harness, pressed, (x, y));
    pointer(&mut harness, moved, (x + 60.0, second));
    pointer(&mut harness, released, (x + 60.0, second));
    harness.settle();
    let chosen = selected(&harness);
    assert!(chosen.contains("paragraph here\n\nSec"), "{chosen:?}");
    let (_, fourth) = point_in(&mut harness, 3, 20.0);
    let (_, first_line) = point_in(&mut harness, 0, 60.0);
    pointer(&mut harness, moved, (x + 40.0, first_line));
    pointer(&mut harness, pressed, (x + 40.0, first_line));
    for step in 1..=10 {
        let y = first_line + (fourth - first_line) * f64::from(step) / 10.0;
        pointer(&mut harness, moved, (x + 40.0, y));
    }
    pointer(&mut harness, released, (x + 40.0, fourth));
    harness.settle();
    assert_ne!(source(&harness), original, "挪了");
    assert!(source(&harness).contains(&chosen), "挪的那段原样在新地方");
}
