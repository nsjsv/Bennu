use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use iced::{keyboard, Point};

use crate::app::{FileBrowser, DOUBLE_CLICK_THRESHOLD};
use crate::config::{self, BlankDoubleClick};
use crate::model::{
    BlankArea, BrowserLocation, BrowserPaneId, BrowserViewMode, Message, PressSpot,
};
use crate::shortcuts::ShortcutAction;

const WORKSPACE: &str = "/workspace";

fn entry(name: &str, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(WORKSPACE).join(name),
        kind,
        EntryMetadata::default(),
        false,
    )
}

fn list_browser(double_click: ShortcutAction) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.user_config.blank_double_click = BlankDoubleClick::Run(double_click.into());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from(WORKSPACE));
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    browser.tab_mut().entries = vec![
        entry("project", FileKind::Directory),
        entry("notes.txt", FileKind::File),
    ]
    .into();
    browser.cursor_position.set(Some(Point::new(100.0, 100.0)));
    browser
}

fn press_blank(browser: &mut FileBrowser, area: BlankArea) {
    drop(browser.update(Message::BlankPressed(BrowserPaneId::PRIMARY, area)));
}

/// 按下再松开：松开收掉第一下开始的框选。
fn click_blank(browser: &mut FileBrowser) {
    press_blank(browser, BlankArea::Pane);
    drop(browser.update(Message::DropTargetReleased(
        BrowserPaneId::PRIMARY,
        PathBuf::from(WORKSPACE),
    )));
}

#[test]
fn double_clicking_blank_runs_the_chosen_command_instead_of_a_marquee() {
    let mut browser = list_browser(ShortcutAction::SelectAll);

    click_blank(&mut browser);
    assert!(browser.tab().selected_paths.is_empty());
    press_blank(&mut browser, BlankArea::Pane);

    assert_eq!(
        browser.tab().selected_paths,
        HashSet::from([
            PathBuf::from("/workspace/project"),
            PathBuf::from("/workspace/notes.txt"),
        ])
    );
    assert!(browser.selection_marquee.is_none());
}

#[test]
fn blank_presses_far_apart_or_too_slow_stay_single_clicks() {
    let mut browser = list_browser(ShortcutAction::SelectAll);
    click_blank(&mut browser);
    browser.cursor_position.set(Some(Point::new(100.0, 105.0)));
    press_blank(&mut browser, BlankArea::Pane);
    assert!(browser.tab().selected_paths.is_empty());
    assert!(browser.selection_marquee.is_some());

    let mut browser = list_browser(ShortcutAction::SelectAll);
    click_blank(&mut browser);
    browser
        .last_pointer_press
        .as_mut()
        .expect("the first press is recorded")
        .at = Instant::now() - DOUBLE_CLICK_THRESHOLD - Duration::from_millis(1);
    press_blank(&mut browser, BlankArea::Pane);
    assert!(browser.tab().selected_paths.is_empty());
    assert!(browser.selection_marquee.is_some());
}

#[test]
fn control_or_shift_blank_presses_never_make_a_double_click() {
    for modifier in [keyboard::Modifiers::CTRL, keyboard::Modifiers::SHIFT] {
        let mut browser = list_browser(ShortcutAction::SelectAll);
        press_blank(&mut browser, BlankArea::Pane);
        browser.keyboard_modifiers = modifier;
        press_blank(&mut browser, BlankArea::Pane);
        browser.keyboard_modifiers = keyboard::Modifiers::default();
        // 按着修饰键的那一下也不当下一次双击的第一下。
        press_blank(&mut browser, BlankArea::Pane);

        assert!(browser.tab().selected_paths.is_empty(), "{modifier:?}");
    }
}

#[test]
fn a_double_click_uses_up_both_presses() {
    let mut browser = list_browser(ShortcutAction::ToggleHiddenFiles);
    let hidden_at_start = browser.options.include_hidden;

    press_blank(&mut browser, BlankArea::Pane);
    press_blank(&mut browser, BlankArea::Pane);
    press_blank(&mut browser, BlankArea::Pane);
    assert_eq!(browser.options.include_hidden, !hidden_at_start);

    press_blank(&mut browser, BlankArea::Pane);
    assert_eq!(browser.options.include_hidden, hidden_at_start);
}

#[test]
fn entry_and_blank_presses_never_pair() {
    let directory = PathBuf::from("/workspace/project");
    let mut browser = list_browser(ShortcutAction::SelectAll);

    drop(browser.handle_flat_entry_clicked(directory.clone()));
    press_blank(&mut browser, BlankArea::Pane);
    assert!(browser.tab().selected_paths.is_empty());

    drop(browser.handle_flat_entry_clicked(directory));
    assert_eq!(
        browser.tab().current_directory(),
        Some(PathBuf::from(WORKSPACE).as_path())
    );
}

#[test]
fn entry_double_click_also_uses_up_both_presses() {
    let path = PathBuf::from("/workspace/notes.txt");
    let other = PathBuf::from("/workspace/project");
    let mut browser = list_browser(ShortcutAction::SelectAll);
    let mut press =
        |path: &PathBuf| browser.press_completes_double_click(PressSpot::Entry(path.clone()));

    assert!(!press(&path));
    assert!(press(&path));
    assert!(!press(&path));
    assert!(!press(&other));
    assert!(press(&other));
}

#[test]
fn choosing_nothing_keeps_the_second_press_a_single_click() {
    let mut browser = list_browser(ShortcutAction::SelectAll);
    browser.user_config.blank_double_click = BlankDoubleClick::Nothing;

    click_blank(&mut browser);
    press_blank(&mut browser, BlankArea::Pane);

    assert!(browser.tab().selected_paths.is_empty());
    assert!(browser.selection_marquee.is_some());
}

#[test]
fn every_kind_of_blank_area_double_clicks() {
    let directory = PathBuf::from("/workspace/project");
    for (view_mode, area) in [
        (BrowserViewMode::List, BlankArea::Pane),
        (BrowserViewMode::Columns, BlankArea::Pane),
        (
            BrowserViewMode::Columns,
            BlankArea::Column(directory.clone()),
        ),
        (BrowserViewMode::Columns, BlankArea::ColumnPlaceholder),
        (BrowserViewMode::Icons, BlankArea::Pane),
        (
            BrowserViewMode::Icons,
            BlankArea::IconGridPanel(directory.clone()),
        ),
    ] {
        let mut browser = list_browser(ShortcutAction::ToggleHiddenFiles);
        browser.tab_mut().choose_view_mode(view_mode);
        let hidden_at_start = browser.options.include_hidden;

        press_blank(&mut browser, area.clone());
        press_blank(&mut browser, area.clone());

        assert_eq!(browser.options.include_hidden, !hidden_at_start, "{area:?}");
    }
}
