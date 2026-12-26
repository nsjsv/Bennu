//! 编辑器里的列表：符号打字时不闪，字紧跟在符号后面，露出原文、收成圆点时字不挪。

use tondo::Key;

use super::{caret_point, focus, key, key_then_frame, shown, source, typed, writer};
use super::{Harness, Writer};

/// 头一行最左边画着符号的那一截现在的样子。
fn marker(harness: &Harness<Writer>) -> Vec<[u8; 4]> {
    (16..36)
        .flat_map(|y| (16..24).map(move |x| harness.pixel(x, y)))
        .collect()
}

#[test]
fn typing_beside_a_marker_leaves_it_alone() {
    for article in ["- a", "12. a", "- [x] a", "> a", "- a `code` b"] {
        let mut harness = writer(article);
        focus(&mut harness);
        key(&mut harness, Key::End);
        let still = marker(&harness);
        assert!(still.iter().any(|pixel| *pixel != still[0]), "{article}");
        for letter in ["b", "c", "d"] {
            key_then_frame(&mut harness, Key::Other, Some(letter));
            for frame in 0..6 {
                assert!(
                    marker(&harness) == still,
                    "{article}：打 {letter} 后第 {frame} 帧"
                );
                harness.frame();
            }
        }
        harness.settle();
    }
}

#[test]
fn the_words_follow_their_marker_as_closely_as_typed() {
    for marker in ["- ", "1. ", "12. "] {
        let mut plain = writer(&format!("x{marker}a"));
        focus(&mut plain);
        let [start, end] = [1, 1 + marker.len()].map(|at| caret_point(&mut plain, at).0);
        let mut harness = writer(&format!("{marker}a"));
        focus(&mut harness);
        let (words, _) = caret_point(&mut harness, marker.len());
        assert!(
            (words - 17.0 - (end - start)).abs() < 1.5,
            "{marker:?}：字离左边 {}，打出来是 {}",
            words - 17.0,
            end - start
        );
        let (raw, _) = caret_point(&mut harness, 0);
        assert!((raw - 17.0).abs() < 1.5, "露出原文时从头排：{raw}");
    }
}

#[test]
fn the_words_stay_put_while_the_marker_turns_into_its_source() {
    for article in ["- words", "7. words", "- a\n  - words", "1. a\n   - words"] {
        let mut harness = writer(article);
        focus(&mut harness);
        let words = article.len() - "words".len();
        let (x, y) = caret_point(&mut harness, words);
        // 字的左边沿：从光标停的地方往右头一列有墨的。
        let edge = |harness: &Harness<Writer>| {
            let paper = harness.pixel(400, y as i32);
            (x as i32 + 1..400)
                .find(|x| (y as i32 - 8..y as i32 + 8).any(|y| harness.pixel(*x, y) != paper))
        };
        key(&mut harness, Key::End);
        let rendered = edge(&harness);
        assert!(!shown(&mut harness).concat().contains(['-', '7']));
        caret_point(&mut harness, words - 2);
        assert!(shown(&mut harness).concat().contains(['-', '7']));
        assert_eq!(edge(&harness), rendered, "{article}");
    }
}

#[test]
fn a_new_item_shows_its_marker_at_once_and_keeps_it() {
    let mut harness = writer("");
    focus(&mut harness);
    typed(&mut harness, "-");
    assert_eq!(shown(&mut harness), ["-"], "还没打完");
    typed(&mut harness, " ");
    assert_eq!(shown(&mut harness), [""], "打了空格就是圆点");
    typed(&mut harness, "a");
    key(&mut harness, Key::Enter);
    assert_eq!(source(&harness), "- a\n- ");
    assert_eq!(shown(&mut harness), ["a", ""]);
}
