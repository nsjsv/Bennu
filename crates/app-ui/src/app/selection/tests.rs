use std::collections::HashSet;
use std::path::PathBuf;

use crate::model::BrowserLocation;
use bennu_theme::scroll_report::ScrollMotion;
use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use iced::{Point, Rectangle, Size};

/// 滚动消息的可视区矩形:原点避开 (0,0),默认光标初值落在视口外,
/// 滚动补偿守卫按"无光标记录"跳过,不打扰本文件的框选断言。
fn scroll_viewport() -> Rectangle {
    Rectangle::new(Point::new(200.0, 120.0), Size::new(600.0, 400.0))
}

use crate::{
    app::FileBrowser,
    config,
    model::{
        AddressEditingSession, AddressEditingSessionId, BrowserPaneId, BrowserViewMode,
        ColumnEntryBounds, ContextMenuState, FileDropTarget as FileDragTarget,
        PaneAddressEditingSession, ScrollbarRegion, SelectionMarquee, SelectionMarqueePhase,
        SelectionMarqueeScrollAnchor, SelectionMarqueeSource,
    },
};

fn test_entry(path: PathBuf, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(
        path,
        kind,
        EntryMetadata {
            len: 0,
            modified: None,
            ..EntryMetadata::default()
        },
        false,
    )
}

fn active_selection_marquee(
    current: Point,
    base_selection: HashSet<PathBuf>,
    preserve_existing: bool,
) -> SelectionMarquee {
    SelectionMarquee {
        gesture_origin: Point::new(0.0, 0.0),
        start: Point::new(0.0, 0.0),
        current,
        source: SelectionMarqueeSource::PaneBlank,
        phase: SelectionMarqueePhase::Selecting,
        scroll_anchor: crate::model::SelectionMarqueeScrollAnchor::List {
            pane_id: BrowserPaneId::PRIMARY,
            offset_y: 0.0,
        },
        base_selection: base_selection.into(),
        preserve_existing,
    }
}

fn entry_bounds(path: PathBuf, x: f32, y: f32, width: f32, height: f32) -> ColumnEntryBounds {
    ColumnEntryBounds {
        pane_id: BrowserPaneId::PRIMARY,
        path,
        bounds: Rectangle {
            x,
            y,
            width,
            height,
        },
    }
}

#[test]
fn marquee_scroll_anchor_tracks_matching_absolute_offsets_without_drift() {
    let pane_id = BrowserPaneId::PRIMARY;
    let mut marquee = active_selection_marquee(Point::new(40.0, 60.0), HashSet::new(), false);
    marquee.start = Point::new(20.0, 30.0);
    marquee.scroll_anchor = SelectionMarqueeScrollAnchor::List {
        pane_id,
        offset_y: 10.0,
    };

    assert!(marquee.sync_scroll_offset(&ScrollbarRegion::PaneList(pane_id), 25.0));
    assert_eq!(marquee.start, Point::new(20.0, 15.0));
    assert!(!marquee.sync_scroll_offset(&ScrollbarRegion::PaneList(pane_id), 25.0));
    assert_eq!(marquee.start, Point::new(20.0, 15.0));
    assert!(marquee.sync_scroll_offset(&ScrollbarRegion::PaneList(pane_id), 5.0));
    assert_eq!(marquee.start, Point::new(20.0, 35.0));
    assert_eq!(marquee.current, Point::new(40.0, 60.0));
    assert!(marquee.sync_scroll_offset(&ScrollbarRegion::PaneList(pane_id), -5.0));
    assert_eq!(marquee.start, Point::new(20.0, 40.0));
    assert!(!marquee.sync_scroll_offset(&ScrollbarRegion::PaneList(pane_id), -10.0));
    assert_eq!(marquee.start, Point::new(20.0, 40.0));
    assert!(!marquee.sync_scroll_offset(&ScrollbarRegion::PaneList(pane_id), f32::NAN));
    assert_eq!(marquee.start, Point::new(20.0, 40.0));
}

#[test]
fn column_marquee_tracks_outer_and_source_column_scroll_only() {
    let pane_id = BrowserPaneId::PRIMARY;
    let directory = PathBuf::from("/workspace/project");
    let mut marquee = active_selection_marquee(Point::new(80.0, 90.0), HashSet::new(), false);
    marquee.start = Point::new(40.0, 50.0);
    marquee.scroll_anchor = SelectionMarqueeScrollAnchor::Column {
        pane_id,
        directory: directory.clone(),
        browser_offset_x: 10.0,
        directory_offset_y: 20.0,
    };

    assert!(marquee.sync_scroll_offset(&ScrollbarRegion::ColumnBrowser(pane_id), 35.0));
    assert_eq!(marquee.start, Point::new(15.0, 50.0));
    assert!(marquee.sync_scroll_offset(
        &ScrollbarRegion::Column {
            pane_id,
            directory: directory.clone(),
        },
        45.0,
    ));
    assert_eq!(marquee.start, Point::new(15.0, 25.0));
    assert!(!marquee.sync_scroll_offset(
        &ScrollbarRegion::Column {
            pane_id,
            directory: PathBuf::from("/workspace/other"),
        },
        100.0,
    ));
    assert!(!marquee.sync_scroll_offset(
        &ScrollbarRegion::Column {
            pane_id: BrowserPaneId(99),
            directory,
        },
        100.0,
    ));
    assert_eq!(marquee.start, Point::new(15.0, 25.0));
}

#[test]
fn selection_marquee_captures_view_specific_scroll_anchor() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
    browser.cursor_position.set(Some(Point::new(30.0, 40.0)));
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.pane_mut().list_viewport = Some(crate::thumbnail_cache::ColumnViewport {
        offset_y: 70.0,
        height: 400.0,
    });

    drop(browser.start_selection_marquee());

    assert!(matches!(
        browser
            .selection_marquee
            .as_ref()
            .map(|marquee| &marquee.scroll_anchor),
        Some(SelectionMarqueeScrollAnchor::List {
            pane_id: BrowserPaneId::PRIMARY,
            offset_y,
        }) if *offset_y == 70.0
    ));

    browser.selection_marquee = None;
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.pane_mut().column_browser_viewport.offset_x = 55.0;
    browser.pane_mut().column_viewports.insert(
        current_dir.clone(),
        crate::thumbnail_cache::ColumnViewport {
            offset_y: 90.0,
            height: 400.0,
        },
    );
    drop(browser.start_column_blank_selection_marquee(current_dir.clone()));

    assert!(matches!(
        browser
            .selection_marquee
            .as_ref()
            .map(|marquee| &marquee.scroll_anchor),
        Some(SelectionMarqueeScrollAnchor::Column {
            pane_id: BrowserPaneId::PRIMARY,
            directory,
            browser_offset_x,
            directory_offset_y,
        }) if directory == &current_dir
            && *browser_offset_x == 55.0
            && *directory_offset_y == 90.0
    ));

    browser.selection_marquee = None;
    browser.tab_mut().choose_view_mode(BrowserViewMode::Icons);
    drop(browser.handle_icon_grid_scrolled(BrowserPaneId::PRIMARY, 120.0, 600.0, 400.0));
    drop(browser.start_selection_marquee());

    assert!(matches!(
        browser
            .selection_marquee
            .as_ref()
            .map(|marquee| &marquee.scroll_anchor),
        Some(SelectionMarqueeScrollAnchor::Icons {
            pane_id: BrowserPaneId::PRIMARY,
            offset_y,
        }) if *offset_y == 120.0
    ));
}

#[test]
fn scroll_motion_preserves_waiting_marquee_phase() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let pane_id = BrowserPaneId::PRIMARY;
    browser.selection_marquee = Some(SelectionMarquee {
        gesture_origin: Point::new(20.0, 30.0),
        start: Point::new(20.0, 30.0),
        current: Point::new(20.0, 30.0),
        source: SelectionMarqueeSource::PaneBlank,
        phase: SelectionMarqueePhase::WaitingForMovement,
        scroll_anchor: SelectionMarqueeScrollAnchor::List {
            pane_id,
            offset_y: 0.0,
        },
        base_selection: Default::default(),
        preserve_existing: false,
    });

    drop(browser.update(crate::model::Message::ListScrolled(
        pane_id,
        10.0,
        scroll_viewport(),
        ScrollMotion::Resting,
    )));

    let marquee = browser
        .selection_marquee
        .as_ref()
        .expect("selection marquee");
    assert_eq!(marquee.phase, SelectionMarqueePhase::WaitingForMovement);
    assert_eq!(marquee.gesture_origin, Point::new(20.0, 30.0));
    assert_eq!(marquee.start, Point::new(20.0, 20.0));
    assert_eq!(marquee.current, Point::new(20.0, 30.0));

    assert!(!browser.update_selection_marquee(Point::new(21.0, 30.0)));
    assert_eq!(
        browser
            .selection_marquee
            .as_ref()
            .expect("selection marquee")
            .phase,
        SelectionMarqueePhase::WaitingForMovement
    );
    assert!(browser.update_selection_marquee(Point::new(30.0, 30.0)));
}

#[test]
fn file_view_scroll_messages_move_the_active_marquee_anchor() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let pane_id = BrowserPaneId::PRIMARY;
    let directory = PathBuf::from("/workspace/project");
    browser.selection_marquee = Some(active_selection_marquee(
        Point::new(80.0, 90.0),
        HashSet::new(),
        false,
    ));
    browser
        .selection_marquee
        .as_mut()
        .expect("selection marquee")
        .start = Point::new(40.0, 50.0);

    drop(browser.update(crate::model::Message::ListScrolled(
        pane_id,
        15.0,
        scroll_viewport(),
        ScrollMotion::Resting,
    )));
    assert_eq!(
        browser
            .selection_marquee
            .as_ref()
            .expect("selection marquee")
            .start,
        Point::new(40.0, 35.0)
    );

    browser
        .selection_marquee
        .as_mut()
        .expect("selection marquee")
        .scroll_anchor = SelectionMarqueeScrollAnchor::Icons {
        pane_id,
        offset_y: 5.0,
    };
    drop(browser.update(crate::model::Message::IconGridScrolled(
        pane_id,
        25.0,
        scroll_viewport(),
        ScrollMotion::Resting,
    )));
    assert_eq!(
        browser
            .selection_marquee
            .as_ref()
            .expect("selection marquee")
            .start,
        Point::new(40.0, 15.0)
    );

    browser
        .selection_marquee
        .as_mut()
        .expect("selection marquee")
        .scroll_anchor = SelectionMarqueeScrollAnchor::Column {
        pane_id,
        directory: directory.clone(),
        browser_offset_x: 10.0,
        directory_offset_y: 20.0,
    };
    drop(browser.update(crate::model::Message::ColumnBrowserScrolled(
        pane_id, 30.0, 600.0,
    )));
    drop(browser.update(crate::model::Message::ColumnScrolled(
        pane_id,
        directory.clone(),
        45.0,
        400.0,
        ScrollMotion::Resting,
    )));
    assert_eq!(
        browser
            .selection_marquee
            .as_ref()
            .expect("selection marquee")
            .start,
        Point::new(20.0, -10.0)
    );

    drop(browser.update(crate::model::Message::ColumnScrolled(
        pane_id,
        PathBuf::from("/workspace/other"),
        100.0,
        400.0,
        ScrollMotion::Resting,
    )));
    assert_eq!(
        browser
            .selection_marquee
            .as_ref()
            .expect("selection marquee")
            .start,
        Point::new(20.0, -10.0)
    );
}

#[test]
fn rectangles_intersect_only_when_areas_overlap() {
    let first = Rectangle {
        x: 0.0,
        y: 0.0,
        width: 20.0,
        height: 20.0,
    };

    assert!(super::marquee::rectangles_intersect(
        first,
        Rectangle {
            x: 10.0,
            y: 10.0,
            width: 20.0,
            height: 20.0,
        }
    ));
    assert!(!super::marquee::rectangles_intersect(
        first,
        Rectangle {
            x: 20.0,
            y: 0.0,
            width: 20.0,
            height: 20.0,
        }
    ));
}

#[test]
fn drag_target_falls_back_from_source_parent_to_pane_directory() {
    let source = PathBuf::from("/right/file.txt");
    let source_parent = PathBuf::from("/right");
    let fallback = PathBuf::from("/left");

    let target = super::resolve_file_drag_target(
        &[source],
        None,
        Some(FileDragTarget::Directory(source_parent)),
        Some(fallback.clone()),
    );

    assert!(matches!(target, Some(FileDragTarget::Directory(path)) if path == fallback));
}

#[test]
fn drag_target_keeps_hovered_directory_in_target_pane() {
    let source = PathBuf::from("/right/file.txt");
    let hovered = PathBuf::from("/left/folder");
    let fallback = PathBuf::from("/left");

    let target = super::resolve_file_drag_target(
        &[source],
        None,
        Some(FileDragTarget::Directory(hovered.clone())),
        Some(fallback),
    );

    assert!(matches!(target, Some(FileDragTarget::Directory(path)) if path == hovered));
}

#[test]
fn drag_target_prefers_release_column_over_stale_hover_target() {
    let source = PathBuf::from("/right/file.txt");
    let stale_hover_target = PathBuf::from("/right");
    let release_column = PathBuf::from("/left/actual-column");
    let fallback = PathBuf::from("/left");

    let target = super::resolve_file_drag_target(
        &[source],
        Some(release_column.clone()),
        Some(FileDragTarget::Directory(stale_hover_target)),
        Some(fallback),
    );

    assert!(matches!(target, Some(FileDragTarget::Directory(path)) if path == release_column));
}

#[test]
fn drag_target_uses_pane_directory_when_hover_target_missing() {
    let source = PathBuf::from("/right/file.txt");
    let fallback = PathBuf::from("/left");

    let target = super::resolve_file_drag_target(&[source], None, None, Some(fallback.clone()));

    assert!(matches!(target, Some(FileDragTarget::Directory(path)) if path == fallback));
}

#[test]
fn marquee_selection_uses_intersecting_bounds() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    let inside = current_dir.join("inside.txt");
    let outside = current_dir.join("outside.txt");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir);
    browser.tab_mut().entries = vec![
        test_entry(inside.clone(), FileKind::File),
        test_entry(outside.clone(), FileKind::File),
    ]
    .into();
    browser.selection_marquee = Some(active_selection_marquee(
        Point::new(50.0, 50.0),
        HashSet::new(),
        false,
    ));

    let command = browser.update_selection_from_column_entry_bounds(vec![
        entry_bounds(inside.clone(), 10.0, 10.0, 20.0, 20.0),
        entry_bounds(outside.clone(), 70.0, 70.0, 20.0, 20.0),
    ]);
    drop(command);

    assert!(browser.is_path_selected(&inside));
    assert!(!browser.is_path_selected(&outside));
    assert_eq!(browser.tab().selected.as_ref(), Some(&inside));
}

#[test]
fn marquee_selection_preserves_existing_selection_when_requested() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    let preserved = current_dir.join("preserved.txt");
    let added = current_dir.join("added.txt");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir);
    browser.tab_mut().entries = vec![
        test_entry(preserved.clone(), FileKind::File),
        test_entry(added.clone(), FileKind::File),
    ]
    .into();
    browser.selection_marquee = Some(active_selection_marquee(
        Point::new(50.0, 50.0),
        HashSet::from([preserved.clone()]),
        true,
    ));

    let command = browser.update_selection_from_column_entry_bounds(vec![entry_bounds(
        added.clone(),
        10.0,
        10.0,
        20.0,
        20.0,
    )]);
    drop(command);

    assert!(browser.is_path_selected(&preserved));
    assert!(browser.is_path_selected(&added));
}

#[test]
fn clicking_current_column_blank_clears_existing_selection() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    let first = current_dir.join("first.txt");
    let second = current_dir.join("second.txt");
    let child_directory = current_dir.join("project");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
    browser.tab_mut().entries = vec![
        test_entry(first.clone(), FileKind::File),
        test_entry(second.clone(), FileKind::File),
        test_entry(child_directory.clone(), FileKind::Directory),
    ]
    .into();
    browser.tab_mut().selected = Some(second.clone());
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([first, second]));
    browser.tab_mut().selection_anchor = Some(child_directory.clone());

    let command = browser.handle_column_blank_clicked(current_dir.clone());
    drop(command);

    assert!(browser.tab().selected.is_none());
    assert!(browser.tab().selected_paths.is_empty());
    assert!(browser.tab().selection_anchor.is_none());
    assert_eq!(browser.tab().current_directory().unwrap(), current_dir);
}

#[test]
fn clicking_child_column_blank_preserves_open_column_context() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    let first = current_dir.join("first.txt");
    let second = current_dir.join("second.txt");
    let child_directory = current_dir.join("project");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
    browser.tab_mut().entries = vec![
        test_entry(first.clone(), FileKind::File),
        test_entry(second.clone(), FileKind::File),
        test_entry(child_directory.clone(), FileKind::Directory),
    ]
    .into();
    browser.tab_mut().selected = Some(second);
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([first]));
    browser.address_editing = Some(PaneAddressEditingSession {
        pane_id: BrowserPaneId::PRIMARY,
        session: AddressEditingSession::new(AddressEditingSessionId(7), &current_dir),
    });
    browser
        .address_editing
        .as_mut()
        .expect("address editing session")
        .session
        .draft = "uncommitted draft".to_owned();

    let command = browser.handle_column_blank_clicked(child_directory.clone());
    drop(command);

    assert_eq!(
        browser.tab().deepest_open_column_directory.as_ref(),
        Some(&child_directory)
    );
    assert_eq!(browser.tab().selected.as_ref(), Some(&child_directory));
    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([child_directory.clone()])
    );
    assert_eq!(
        browser.tab().selection_anchor.as_ref(),
        Some(&child_directory)
    );
    assert_eq!(browser.tab().current_directory().unwrap(), current_dir);
    assert_eq!(
        browser
            .address_editing
            .as_ref()
            .map(|editing| editing.session.draft.as_str()),
        Some("uncommitted draft")
    );
}

#[test]
fn clicking_column_placeholder_preserves_open_columns_and_selection() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    let child_directory = current_dir.join("project");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
    browser.tab_mut().entries =
        vec![test_entry(child_directory.clone(), FileKind::Directory)].into();
    browser.tab_mut().deepest_open_column_directory = Some(child_directory.clone());
    browser.tab_mut().selected = Some(child_directory.clone());
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([child_directory.clone()]));
    browser.tab_mut().selection_anchor = Some(child_directory.clone());

    let command = browser.handle_column_placeholder_pressed();
    drop(command);

    assert_eq!(
        browser.tab().deepest_open_column_directory.as_ref(),
        Some(&child_directory)
    );
    assert_eq!(browser.tab().selected.as_ref(), Some(&child_directory));
    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([child_directory.clone()])
    );
    assert_eq!(
        browser.tab().selection_anchor.as_ref(),
        Some(&child_directory)
    );
    assert_eq!(
        crate::three_column_view::column_directories(&browser),
        vec![
            browser.tab().current_directory().unwrap().to_path_buf(),
            child_directory.clone()
        ]
    );
    assert_eq!(browser.tab().current_directory().unwrap(), current_dir);
}

#[test]
fn pressing_current_column_blank_clears_selection_before_release() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    let first = current_dir.join("first.txt");
    let second = current_dir.join("second.txt");
    let child_directory = current_dir.join("project");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
    browser.tab_mut().entries = vec![
        test_entry(first.clone(), FileKind::File),
        test_entry(second.clone(), FileKind::File),
        test_entry(child_directory.clone(), FileKind::Directory),
    ]
    .into();
    browser.tab_mut().selected = Some(second.clone());
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([first, second]));
    browser.tab_mut().selection_anchor = Some(child_directory.clone());

    let command = browser.start_column_blank_selection_marquee(current_dir.clone());
    drop(command);

    assert!(browser.tab().selected.is_none());
    assert!(browser.tab().selected_paths.is_empty());
    assert!(browser.tab().selection_anchor.is_none());
    assert!(browser.selection_marquee.is_some());
    assert_eq!(browser.tab().current_directory().unwrap(), current_dir);
}

#[test]
fn pressing_child_column_blank_preserves_open_column_before_release() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    let first = current_dir.join("first.txt");
    let second = current_dir.join("second.txt");
    let child_directory = current_dir.join("project");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
    browser.tab_mut().entries = vec![
        test_entry(first.clone(), FileKind::File),
        test_entry(second.clone(), FileKind::File),
        test_entry(child_directory.clone(), FileKind::Directory),
    ]
    .into();
    browser.tab_mut().selected = Some(second);
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([first]));
    browser.tab_mut().deepest_open_column_directory = Some(child_directory.clone());

    let command = browser.start_column_blank_selection_marquee(child_directory.clone());
    drop(command);

    assert_eq!(
        browser.tab().deepest_open_column_directory.as_ref(),
        Some(&child_directory)
    );
    assert_eq!(browser.tab().selected.as_ref(), Some(&child_directory));
    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([child_directory.clone()])
    );
    assert_eq!(
        browser.tab().selection_anchor.as_ref(),
        Some(&child_directory)
    );
    assert!(browser.selection_marquee.is_some());
    assert_eq!(browser.tab().current_directory().unwrap(), current_dir);
}

#[test]
fn dragging_child_column_blank_preserves_open_column_context() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    let first = current_dir.join("first.txt");
    let second = current_dir.join("second.txt");
    let child_directory = current_dir.join("project");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
    browser.tab_mut().entries = vec![
        test_entry(first.clone(), FileKind::File),
        test_entry(second.clone(), FileKind::File),
        test_entry(child_directory.clone(), FileKind::Directory),
    ]
    .into();
    browser.tab_mut().selected = Some(second);
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([first]));
    browser.tab_mut().deepest_open_column_directory = Some(child_directory.clone());

    let press_command = browser.start_column_blank_selection_marquee(child_directory.clone());
    drop(press_command);
    browser
        .selection_marquee
        .as_mut()
        .expect("selection marquee starts")
        .phase = SelectionMarqueePhase::Selecting;

    let drag_command = browser.update_selection_from_column_entry_bounds(Vec::new());
    drop(drag_command);

    assert_eq!(
        browser.tab().deepest_open_column_directory.as_ref(),
        Some(&child_directory)
    );
    assert_eq!(
        crate::three_column_view::column_directories(&browser),
        vec![
            browser.tab().current_directory().unwrap().to_path_buf(),
            child_directory.clone()
        ]
    );
    assert!(browser.tab().selected.is_none());
    assert!(browser.tab().selected_paths.is_empty());
    assert_eq!(browser.tab().current_directory().unwrap(), current_dir);
}

#[test]
fn releasing_selected_item_without_drag_collapses_multi_selection() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    let first = current_dir.join("first.txt");
    let second = current_dir.join("second.txt");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir);
    browser.tab_mut().entries = vec![
        test_entry(first.clone(), FileKind::File),
        test_entry(second.clone(), FileKind::File),
    ]
    .into();
    browser.tab_mut().selected = Some(first.clone());
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([first.clone(), second.clone()]));

    let press_command = browser.handle_column_entry_clicked(second.clone());
    drop(press_command);
    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([first, second.clone()])
    );

    let release_command = browser.finish_drag_selection(None);
    drop(release_command);

    assert_eq!(browser.tab().selected.as_ref(), Some(&second));
    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([second.clone()])
    );
    assert_eq!(browser.tab().selection_anchor.as_ref(), Some(&second));
}

#[test]
fn right_clicking_directory_selects_menu_target_without_focusing_it() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let current_dir = PathBuf::from("/workspace");
    let directory = current_dir.join("project");
    browser.tab_mut().location = BrowserLocation::Directory(current_dir.clone());
    browser.tab_mut().entries = vec![test_entry(directory.clone(), FileKind::Directory)].into();
    browser.tab_mut().selected = None;
    browser.tab_mut().selected_paths.clear();
    browser.tab_mut().expanded_directories.clear();

    let command = browser.handle_entry_right_clicked(directory.clone());
    drop(command);

    assert_eq!(browser.tab().current_directory().unwrap(), current_dir);
    assert!(browser.tab().selected.is_none());
    assert!(browser.is_path_selected(&directory));
    assert!(!browser.tab().expanded_directories.contains_key(&directory));

    let ContextMenuState::FileArea(context_menu) =
        browser.context_menu.as_ref().expect("context menu opens")
    else {
        panic!("file context menu opens");
    };
    assert_eq!(context_menu.target.as_ref(), Some(&directory));
    assert_eq!(
        context_menu.target_kind,
        crate::model::FileMenuTargetKind::Folder
    );
    assert_eq!(
        browser.paste_target().map(|target| target.directory),
        Some(current_dir)
    );
}

#[test]
fn iced_file_drag_keeps_sidebar_trash_non_drop_target() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let source = PathBuf::from("/workspace/report.txt");
    let destination = PathBuf::from("/workspace/destination");
    browser.tab_mut().entries = vec![test_entry(source.clone(), FileKind::File)].into();
    browser.tab_mut().selected_paths.insert(source.clone());
    browser.cursor_position.set(Some(Point::new(0.0, 0.0)));
    drop(browser.start_file_drag(
        source,
        crate::model::FileDragStationaryAction::SelectionOnly,
        Vec::new(),
    ));
    drop(browser.update_file_drag(Point::new(10.0, 0.0)));

    drop(browser.handle_sidebar_hovered(destination.clone()));
    assert!(matches!(
        browser
            .file_drop_session
            .as_ref()
            .and_then(|session| session.hovered_target.as_ref()),
        Some(FileDragTarget::Directory(directory)) if directory == &destination
    ));

    drop(browser.handle_sidebar_trash_hovered());
    assert!(browser
        .file_drop_session
        .as_ref()
        .is_some_and(|session| session.hovered_target.is_none()));
}

#[test]
fn symlink_menu_entry_gates_out_remote_mount_selection() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let mount = PathBuf::from("/run/user/1000/gvfs/mtp:host=phone");
    let remote_file = mount.join("DCIM/photo.jpg");
    let local_file = PathBuf::from("/workspace/report.txt");
    browser.tab_mut().location = BrowserLocation::Directory(mount.clone());
    browser.tab_mut().entries = vec![
        test_entry(remote_file.clone(), FileKind::File),
        test_entry(local_file.clone(), FileKind::File),
    ]
    .into();

    let connection = desktop_linux::NetworkConnection::new(
        desktop_linux::NetworkConnectionId::new("phone"),
        "Phone",
        desktop_linux::NetworkProtocol::Smb,
        "smb://phone/share",
    )
    .unwrap();
    let id = connection.id.clone();
    browser.network_connections =
        crate::network_connections::NetworkConnectionState::from_connections(vec![connection]);
    browser
        .network_connections
        .accept_loaded(vec![(id, desktop_linux::NetworkMountState::Mounted(mount))]);

    // 远程选中:整份选中按远程处理,不提供创建符号链接。
    browser.tab_mut().selected_paths = std::iter::once(remote_file.clone()).collect();
    browser.tab_mut().selected = Some(remote_file.clone());
    drop(browser.handle_entry_right_clicked(remote_file.clone()));
    let ContextMenuState::FileArea(remote_menu) =
        browser.context_menu.as_ref().expect("context menu opens")
    else {
        panic!("file context menu opens");
    };
    assert!(!remote_menu.selection.can_create_symlink);

    // 本地选中不受影响。
    browser.tab_mut().selected_paths = std::iter::once(local_file.clone()).collect();
    browser.tab_mut().selected = Some(local_file.clone());
    drop(browser.handle_entry_right_clicked(local_file.clone()));
    let ContextMenuState::FileArea(local_menu) =
        browser.context_menu.as_ref().expect("context menu opens")
    else {
        panic!("file context menu opens");
    };
    assert!(local_menu.selection.can_create_symlink);
}

#[test]
fn blank_menu_carries_grouping_entry_only_in_grouping_capable_views() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let grouping_entry_visible = |browser: &FileBrowser| {
        let ContextMenuState::FileArea(menu) =
            browser.context_menu.as_ref().expect("context menu opens")
        else {
            panic!("blank right click opens the file area menu");
        };
        menu.grouping_entry_visible
    };

    // 多栏视图不做分组:菜单照常打开,但不携带分组方式入口。
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    drop(browser.handle_blank_area_right_clicked(PathBuf::from("/tmp")));
    assert!(!grouping_entry_visible(&browser));

    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    drop(browser.handle_blank_area_right_clicked(PathBuf::from("/tmp")));
    assert!(grouping_entry_visible(&browser));

    browser.tab_mut().choose_view_mode(BrowserViewMode::Icons);
    drop(browser.handle_blank_area_right_clicked(PathBuf::from("/tmp")));
    assert!(grouping_entry_visible(&browser));
}

#[test]
fn entry_menu_never_carries_grouping_entry() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    let file = PathBuf::from("/tmp/notes.txt");
    browser.tab_mut().selected_paths = std::iter::once(file.clone()).collect();
    browser.tab_mut().selected = Some(file.clone());

    drop(browser.handle_entry_right_clicked(file));
    let ContextMenuState::FileArea(menu) =
        browser.context_menu.as_ref().expect("context menu opens")
    else {
        panic!("entry right click opens the file area menu");
    };
    assert!(menu.target.is_some());
    assert!(!menu.grouping_entry_visible);
}

/// 渲染行用 `DirectoryEntry::expands_as_directory`，事件入口只有路径时用
/// `entry_acts_as_directory`：两种入口必须同口径。指向文件夹的链接当文件夹，打开时进链接自己的路径。
#[test]
fn path_lookup_and_entry_rule_agree_on_directories_archives_and_links() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/tmp"));
    let link = |name: &str, link_target| {
        DirectoryEntry::new(
            PathBuf::from("/tmp").join(name),
            FileKind::Symlink,
            EntryMetadata {
                link_target,
                ..EntryMetadata::default()
            },
            false,
        )
    };
    let entries = vec![
        test_entry(PathBuf::from("/tmp/photos"), FileKind::Directory),
        test_entry(PathBuf::from("/tmp/photos.7z"), FileKind::File),
        test_entry(PathBuf::from("/tmp/notes.txt"), FileKind::File),
        link("linked", Some(file_core::LinkTarget::Directory)),
        link("not-yet-followed", None),
    ];
    browser.tab_mut().entries = entries.clone().into();

    for entry in &entries {
        assert_eq!(
            browser.entry_acts_as_directory(entry.path()),
            entry.expands_as_directory(),
            "{:?}",
            entry.path()
        );
    }
    assert!(entries[1].expands_as_directory());
    assert!(!entries[2].expands_as_directory());
    assert!(entries[3].expands_as_directory());
    assert!(!entries[4].expands_as_directory());

    drop(browser.activate_path(entries[3].path().to_path_buf()));
    assert_eq!(browser.tab().current_directory(), Some(entries[3].path()));
}
