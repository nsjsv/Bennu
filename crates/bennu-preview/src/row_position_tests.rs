//! 文本查看器的纵向位置（[`super::RowPosition`]）：按行走、到底贴住、量过的行高只增不减、顶上那一行没了落到最近的。

use super::RowPosition;
use crate::text_document::{document_from_bytes, TextJump, TextPreviewDocument};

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
    assert_eq!(position.scroll_by(&document, 50.0, &mut |_| 20.0), 50.0);
    assert_eq!(position.anchor, document.rows()[2].start, "走过两行半");
    assert_eq!(position.pixel, 10.0);
    // 一共 400 高、视口 100：最多滚到 300。
    assert_eq!(
        position.scroll_by(&document, 1000.0, &mut |_| 20.0),
        250.0,
        "被夹住的不算"
    );
    let last = *position.visible(&document).last().expect("看得见的行");
    assert_eq!(last.index, document.rows().len() - 1);
    assert!(
        (last.y + last.height - 100.0).abs() < 0.01,
        "最后一行贴住底边"
    );
    assert!(position.at_bottom(&document));
    assert_eq!(
        position.scroll_by(&document, -1000.0, &mut |_| 20.0),
        -300.0
    );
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

#[test]
fn the_scroll_bar_goes_by_bytes_when_only_part_of_the_file_is_read() {
    let document = document_from_bytes(lines(200_000), TextJump::Start);
    assert!(!document.at_end(), "只读进来开头一段");
    let mut position = position();
    assert_eq!(position.fraction(&document), 0.0);
    assert!(position.share(&document) < 0.01, "滑块很短");
    match position.scroll_to_fraction(&document, 0.5, &mut |_| 20.0) {
        Some(TextJump::Offset(offset)) => {
            let half = document.len() / 2;
            assert!(
                offset.abs_diff(half) < document.len() / 100,
                "跳到一半的字节：{offset}"
            );
        }
        other => panic!("一半在窗口外，交给引擎读：{other:?}"),
    }
}

#[test]
fn the_scroll_bar_goes_by_pixels_when_the_whole_file_is_read() {
    let document = document_from_bytes(lines(20), TextJump::Start);
    let mut position = position();
    // 400 高、视口 100：一半是 150。
    assert_eq!(
        position.scroll_to_fraction(&document, 0.5, &mut |_| 20.0),
        None
    );
    assert_eq!(position.anchor, document.rows()[7].start);
    assert_eq!(position.pixel, 10.0);
    assert!((position.fraction(&document) - 0.5).abs() < 1e-6);
    assert!((position.share(&document) - 0.25).abs() < 1e-6);
}

/// 没看到过的行按一行估，真排出来有三行高：一次就到真的底，不用拖好几次。
#[test]
fn going_to_the_bottom_measures_the_last_rows_first() {
    let document = document_from_bytes(lines(20), TextJump::Start);
    for go in [
        |position: &mut RowPosition, document: &TextPreviewDocument| {
            position.scroll_to_fraction(document, 1.0, &mut |_| 60.0);
        },
        |position: &mut RowPosition, document: &TextPreviewDocument| {
            position.scroll_by(document, 1000.0, &mut |_| 60.0);
        },
    ] {
        let mut position = position();
        go(&mut position, &document);
        assert_eq!(position.anchor, document.rows()[18].start);
        assert_eq!(position.pixel, 20.0, "最后两行 120 高，视口 100");
        assert!(position.at_bottom(&document));
    }
}

/// 往上滚进来的行比估的高：看着的那一行只往下走滚的那么多，不跳。
#[test]
fn scrolling_up_past_tall_rows_keeps_what_is_in_sight_in_step() {
    let document = document_from_bytes(lines(20), TextJump::Start);
    let mut position = position();
    position.anchor = document.rows()[10].start;
    assert_eq!(position.scroll_by(&document, -15.0, &mut |_| 60.0), -15.0);
    let rows = position.visible(&document);
    let watched = rows.iter().find(|row| row.index == 10).expect("还看得见");
    assert_eq!(watched.y, 15.0);
}
