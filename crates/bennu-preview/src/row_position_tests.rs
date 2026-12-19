//! 文本查看器的纵向位置（[`super::RowPosition`]）：按行走、到底贴住、量过的行高只增不减、顶上那一行没了落到最近的。

use super::RowPosition;
use crate::text_document::{document_from_bytes, TextJump};

fn lines(count: usize) -> Vec<u8> {
    (0..count)
        .map(|index| format!("line {index}\n"))
        .collect::<String>()
        .into_bytes()
}

fn position() -> RowPosition {
    RowPosition {
        line_height: 20.0,
        viewport_height: 100.0,
        ..RowPosition::default()
    }
}

#[test]
fn scrolling_walks_rows_and_stops_with_the_last_row_at_the_bottom() {
    let document = document_from_bytes(lines(20), TextJump::Start);
    let mut position = position();
    assert_eq!(position.scroll_by(&document, 50.0), 50.0);
    assert_eq!(position.anchor, document.rows()[2].start, "走过两行半");
    assert_eq!(position.pixel, 10.0);
    // 一共 400 高、视口 100：最多滚到 300。
    assert_eq!(position.scroll_by(&document, 1000.0), 250.0, "被夹住的不算");
    let last = *position.visible(&document).last().expect("看得见的行");
    assert_eq!(last.index, document.rows().len() - 1);
    assert!(
        (last.y + last.height - 100.0).abs() < 0.01,
        "最后一行贴住底边"
    );
    assert!(position.at_bottom(&document));
    assert_eq!(position.scroll_by(&document, -1000.0), -300.0);
    assert_eq!((position.anchor, position.pixel), (0, 0.0));
}

#[test]
fn measured_heights_only_grow_and_visible_rows_follow_them() {
    let document = document_from_bytes(lines(20), TextJump::Start);
    let mut position = position();
    let second = document.rows()[1].start;
    position.note_height(second, 60.0);
    position.note_height(second, 30.0);
    assert_eq!(position.row_height(second), 60.0, "只增不减");
    let visible: Vec<f32> = position
        .visible(&document)
        .iter()
        .map(|row| row.y)
        .collect();
    assert_eq!(visible, [0.0, 20.0, 80.0], "第二行三倍高");
}

#[test]
fn an_anchor_inside_a_row_snaps_to_its_start() {
    let document = document_from_bytes(lines(20), TextJump::Start);
    let mut position = position();
    position.anchor = document.rows()[3].start + 2;
    position.pixel = 5.0;
    position.normalize(&document);
    assert_eq!(
        (position.anchor, position.pixel),
        (document.rows()[3].start, 0.0)
    );
}
