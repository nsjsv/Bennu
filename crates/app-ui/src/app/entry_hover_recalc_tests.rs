// hover 滚动补偿的单元测试:hovered_entry 恒等于光标正下方的条目。
// 覆盖:滚动后 hover 跟随光标所在行、落点在组头/表尾空白 → None、
// 光标未知或不在视口内不动作、索引栏进入清空且屏障存续期间
// 滚动补偿不命中、大图网格同构。
use std::path::PathBuf;

use bennu_theme::scroll_report::ScrollMotion;
use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use bennu_ui_types::{Point, Rectangle, Size};

use super::super::FileBrowser;
use crate::config;
use crate::list_view::{ListGeometry, LIST_HEADER_HEIGHT, LIST_ROW_HEIGHT};
use crate::model::BrowserLocation;
use crate::model::{BrowserPaneId, BrowserViewMode, FileGroupingMode, Message};

const PANE_ID: BrowserPaneId = BrowserPaneId::PRIMARY;

fn list_viewport() -> Rectangle {
    Rectangle::new(Point::new(200.0, 120.0), Size::new(600.0, 500.0))
}

fn file_entry(path: &str) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(path),
        FileKind::File,
        EntryMetadata::default(),
        false,
    )
}

fn list_browser(paths: &[&str]) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().entries = paths.iter().map(|path| file_entry(path)).collect();
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser
}

/// 列表内容坐标(含表头留量)对应的窗口光标位置:行流 y + 视口原点。
fn cursor_at_content_y(content_y: f32) -> Option<Point> {
    let viewport = list_viewport();
    Some(Point::new(viewport.x + 100.0, viewport.y + content_y))
}

#[test]
fn list_scroll_moves_hover_to_the_entry_under_the_cursor() {
    let mut browser = list_browser(&["/workspace/a.txt", "/workspace/b.txt", "/workspace/c.txt"]);
    // 光标静止在第 2 行(b.txt)中部:滚动不产生指针事件,补偿必须
    // 把高亮带过来。
    browser.cursor_position.set(cursor_at_content_y(
        LIST_HEADER_HEIGHT + 1.5 * LIST_ROW_HEIGHT,
    ));

    drop(browser.update(Message::ListScrolled(
        PANE_ID,
        0.0,
        list_viewport(),
        ScrollMotion::Resting,
    )));

    assert_eq!(
        browser.hovered_entry,
        Some(PathBuf::from("/workspace/b.txt"))
    );
}

#[test]
fn pointer_motion_records_the_position_that_scroll_recalc_reads() {
    let mut browser = list_browser(&["/workspace/a.txt", "/workspace/b.txt", "/workspace/c.txt"]);
    let position = cursor_at_content_y(LIST_HEADER_HEIGHT + 1.5 * LIST_ROW_HEIGHT)
        .expect("a position inside the list viewport");

    drop(browser.update(Message::CursorMoved {
        window: browser.main_window,
        position,
    }));
    assert_eq!(browser.cursor_position.get(), Some(position));

    drop(browser.update(Message::ListScrolled(
        PANE_ID,
        0.0,
        list_viewport(),
        ScrollMotion::Resting,
    )));
    assert_eq!(
        browser.hovered_entry,
        Some(PathBuf::from("/workspace/b.txt"))
    );
}

#[test]
fn list_scroll_over_header_or_trailing_blank_clears_hover() {
    let mut browser = list_browser(&["/workspace/a.txt", "/workspace/b.txt"]);
    browser.hovered_entry = Some(PathBuf::from("/workspace/a.txt"));
    // 表头行上:不是条目。
    browser
        .cursor_position
        .set(cursor_at_content_y(LIST_HEADER_HEIGHT / 2.0));
    drop(browser.update(Message::ListScrolled(
        PANE_ID,
        0.0,
        list_viewport(),
        ScrollMotion::Resting,
    )));
    assert_eq!(browser.hovered_entry, None);

    // 表尾空白(内容总高之外):同样无处可指。
    let content_height = LIST_HEADER_HEIGHT + 2.0 * LIST_ROW_HEIGHT;
    browser.hovered_entry = Some(PathBuf::from("/workspace/a.txt"));
    browser
        .cursor_position
        .set(cursor_at_content_y(content_height + LIST_ROW_HEIGHT));
    drop(browser.update(Message::ListScrolled(
        PANE_ID,
        0.0,
        list_viewport(),
        ScrollMotion::Resting,
    )));
    assert_eq!(browser.hovered_entry, None);
}

#[test]
fn list_scroll_over_group_header_clears_hover() {
    let mut browser = list_browser(&["/workspace/apple.txt", "/workspace/zebra.txt"]);
    browser.user_config.file_grouping = FileGroupingMode::NameInitial;
    browser.compute_root_groups_now();
    // 行流:[组头A, apple, 组头Z, zebra];光标压在组头 Z 上。
    let row_height = ListGeometry::for_level(browser.user_config().list_view_density).row_height;
    browser.hovered_entry = Some(PathBuf::from("/workspace/apple.txt"));
    browser.cursor_position.set(cursor_at_content_y(
        LIST_HEADER_HEIGHT + row_height + crate::list_view::LIST_GROUP_HEADER_HEIGHT + 10.0,
    ));

    drop(browser.update(Message::ListScrolled(
        PANE_ID,
        0.0,
        list_viewport(),
        ScrollMotion::Resting,
    )));

    assert_eq!(browser.hovered_entry, None);
}

#[test]
fn list_scroll_with_cursor_outside_viewport_keeps_event_channel_hover() {
    let mut browser = list_browser(&["/workspace/a.txt", "/workspace/b.txt"]);
    browser.hovered_entry = Some(PathBuf::from("/workspace/a.txt"));
    // 光标在视口之外(例如在别的窗格):等值守卫语义,不动作。
    browser.cursor_position.set(Some(Point::new(10.0, 10.0)));

    drop(browser.update(Message::ListScrolled(
        PANE_ID,
        0.0,
        list_viewport(),
        ScrollMotion::Resting,
    )));

    assert_eq!(
        browser.hovered_entry,
        Some(PathBuf::from("/workspace/a.txt"))
    );
}

#[test]
fn scroll_before_any_pointer_event_keeps_event_channel_hover() {
    let mut browser = list_browser(&["/workspace/a.txt", "/workspace/b.txt"]);
    browser.hovered_entry = Some(PathBuf::from("/workspace/a.txt"));
    assert_eq!(browser.cursor_position.get(), None);
    // 视口盖住窗口原点：旧的 (0,0) 初值会被当成真实光标而重算 hover。
    let viewport_over_origin = Rectangle::new(Point::new(0.0, 0.0), Size::new(600.0, 500.0));

    drop(browser.update(Message::ListScrolled(
        PANE_ID,
        0.0,
        viewport_over_origin,
        ScrollMotion::Resting,
    )));

    assert_eq!(
        browser.hovered_entry,
        Some(PathBuf::from("/workspace/a.txt"))
    );
}

/// 索引栏随分组出现/消失，消失的栏发不出 exit：条目或分组一变，屏障就
/// 在那次转换里作废，滚动补偿之后不会被一个已经不存在的栏挡住。
#[test]
fn rail_barrier_is_dropped_when_entries_or_grouping_change() {
    let mut browser = list_browser(&["/workspace/a.txt", "/workspace/b.txt"]);

    browser.hovered_grouping_rail_pane = Some(PANE_ID);
    browser.entries_replaced();
    assert_eq!(browser.hovered_grouping_rail_pane, None);

    browser.hovered_grouping_rail_pane = Some(PANE_ID);
    drop(browser.update(Message::FileGroupingModeSelected(
        FileGroupingMode::NameInitial,
    )));
    assert_eq!(browser.hovered_grouping_rail_pane, None);
}

