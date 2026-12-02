//! 鼠标框选：按几何命中、Ctrl 保留、拖着滚动、单选窗口不框。

use super::*;
use crate::picker_session::expansion::{LIST_HEADER_HEIGHT, LIST_ROW_HEIGHT};
use crate::picker_session::marquee::AreaPoint;
use crate::picker_session::scrollbar::ScrollbarViewport;
use bennu_theme::column_geometry::{ColumnEntryGeometry, COLUMN_PADDING};
use bennu_theme::icon_grid_geometry::{
    grid_gap, row_height, tile_width, ICON_GRID_CONTENT_PADDING,
};
use bennu_theme::scroll_report::ScrollMotion;

fn multi_session(count: usize) -> PickerSession {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: true,
        directory: false,
    });
    let names: Vec<String> = (0..count).map(|index| format!("f{index:02}.txt")).collect();
    let entries: Vec<(&str, FileKind)> = names
        .iter()
        .map(|name| (name.as_str(), FileKind::File))
        .collect();
    seeded_listing(&mut session, &entries);
    session
}

fn press(region: SessionScrollRegion, x: f32, y: f32, gesture: SelectionGesture) -> SessionMessage {
    SessionMessage::MarqueePressed {
        region,
        at: AreaPoint { x, y },
        gesture,
    }
}

fn drag(region: SessionScrollRegion, x: f32, y: f32) -> SessionMessage {
    SessionMessage::MarqueeDragged {
        region,
        at: AreaPoint { x, y },
    }
}

fn list_viewport(offset_y: f32, width: f32) -> ScrollbarViewport {
    ScrollbarViewport {
        offset_x: 0.0,
        offset_y,
        viewport_width: width,
        viewport_height: 300.0,
        content_width: width,
        content_height: 2000.0,
    }
}

#[test]
fn a_list_marquee_selects_the_rows_it_crosses_and_ctrl_keeps_the_old_selection() {
    let mut session = multi_session(5);
    let list = SessionScrollRegion::List;
    let below_rows = LIST_HEADER_HEIGHT + 5.0 * LIST_ROW_HEIGHT + 10.0;

    // 从最后一行下面的空白往上拉到第 1 行里：1–4 行选中。
    session.update(press(list, 10.0, below_rows, SelectionGesture::Replace));
    session.update(drag(list, 10.0, LIST_HEADER_HEIGHT + LIST_ROW_HEIGHT + 5.0));
    assert_eq!(session.selection(), &[1, 2, 3, 4]);
    assert!(session.marquee_rectangle(list).is_some());
    session.update(SessionMessage::MarqueeReleased);
    assert!(session.marquee_rectangle(list).is_none());

    // 先点选第 0 行，再按着 Ctrl 从下面框到第 2 行，再缩回第 3 行：0、3、4（框缩回去的不再算）。
    session.update(session.entry_click(0, false, false));
    session.update(press(list, 10.0, below_rows, SelectionGesture::Toggle));
    session.update(drag(
        list,
        10.0,
        LIST_HEADER_HEIGHT + 2.0 * LIST_ROW_HEIGHT + 5.0,
    ));
    assert_eq!(session.selection(), &[0, 2, 3, 4]);
    session.update(drag(
        list,
        10.0,
        LIST_HEADER_HEIGHT + 4.0 * LIST_ROW_HEIGHT - 5.0,
    ));
    assert_eq!(session.selection(), &[0, 3, 4]);

    // 空白处只点一下（不拖）：清掉选中。
    session.update(SessionMessage::MarqueeReleased);
    session.update(press(list, 10.0, below_rows, SelectionGesture::Replace));
    session.update(SessionMessage::MarqueeReleased);
    assert!(session.selection().is_empty());
}

#[test]
fn an_icon_marquee_hits_tiles_by_grid_geometry() {
    let mut session = multi_session(9);
    session.update(SessionMessage::ViewModeSelected {
        mode: PickerViewMode::Icons,
    });
    // 宽 528：3 列（与可见区间测试同一宽度）。
    session.handle_scroll_message(SessionMessage::ScrollbarLayoutVerified {
        region: SessionScrollRegion::List,
        viewport: list_viewport(0.0, 528.0),
    });
    assert_eq!(session.icon_grid_column_count(), 3);
    let edge = ICON_GRID_EDGE;
    let center_of = |index: usize| {
        let column = (index % 3) as f32;
        let row = (index / 3) as f32;
        (
            ICON_GRID_CONTENT_PADDING
                + column * (tile_width(edge) + grid_gap(edge))
                + tile_width(edge) / 2.0,
            ICON_GRID_CONTENT_PADDING + row * row_height(edge) + 10.0,
        )
    };
    let list = SessionScrollRegion::List;
    session.update(press(list, 1.0, 1.0, SelectionGesture::Replace));
    let (x, y) = center_of(4);
    session.update(drag(list, x, y));
    assert_eq!(session.selection(), &[0, 1, 3, 4]);
}

#[test]
fn a_lane_marquee_selects_in_that_lane_only() {
    let mut session = multi_session(6);
    session.update(SessionMessage::ViewModeSelected {
        mode: PickerViewMode::Columns,
    });
    let geometry = ColumnEntryGeometry::for_scale(crate::picker_session::COLUMNS_SCALE);
    let lane = SessionScrollRegion::ColumnsLane(0);
    let top = f32::from(COLUMN_PADDING[0]);
    session.update(press(lane, 5.0, top + 1.0, SelectionGesture::Replace));
    session.update(drag(
        lane,
        5.0,
        top + 2.0 * geometry.entry_scroll_height + 2.0,
    ));
    let selected: Vec<String> = session
        .selected_paths()
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(selected, ["f00.txt", "f01.txt", "f02.txt"]);
}

#[test]
fn the_marquee_start_stays_in_the_content_while_scrolling() {
    let mut session = multi_session(20);
    let list = SessionScrollRegion::List;
    session.update(press(
        list,
        10.0,
        LIST_HEADER_HEIGHT + 2.0,
        SelectionGesture::Replace,
    ));
    session.update(drag(list, 10.0, LIST_HEADER_HEIGHT + LIST_ROW_HEIGHT + 2.0));
    assert_eq!(session.selection(), &[0, 1]);
    // 按着不动、滚轮往下滚 5 行：指针下面换成第 6 行，起点还在第 0 行。
    session.handle_scroll_message(SessionMessage::ScrollReported {
        region: list,
        viewport: list_viewport(5.0 * LIST_ROW_HEIGHT, 600.0),
        motion: ScrollMotion::Moving,
    });
    assert_eq!(session.selection(), &[0, 1, 2, 3, 4, 5, 6]);
    // 框选中每次滚动都要报。
    assert_eq!(
        session.list_scroll_quiet(&session.list_row_window()),
        0.0..0.0
    );
}

#[test]
fn single_selection_windows_do_not_draw_a_marquee() {
    let (mut session, _receiver) = session(PickerKind::OpenFile {
        multiple: false,
        directory: false,
    });
    seeded_listing(
        &mut session,
        &[("a.txt", FileKind::File), ("b.txt", FileKind::File)],
    );
    session.update(session.entry_click(0, false, false));
    let list = SessionScrollRegion::List;
    session.update(press(list, 10.0, 200.0, SelectionGesture::Replace));
    session.update(drag(list, 10.0, LIST_HEADER_HEIGHT + 2.0));
    assert!(session.selection().is_empty());
    assert!(session.marquee_rectangle(list).is_none());
}
