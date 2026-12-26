// 选中就是几段范围，这里只选一段。
#![allow(clippy::single_range_in_vec_init)]

use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use crate::app::FileBrowser;
use crate::config::default_user_config;
use crate::model::{BrowserLocation, BrowserPaneId, ListSelection, Message};

const PANE: BrowserPaneId = BrowserPaneId::PRIMARY;

fn browser_with_item_two_chosen() -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().entries = (0..6)
        .map(|index| {
            DirectoryEntry::new(
                PathBuf::from(format!("/workspace/item-{index}")),
                FileKind::File,
                EntryMetadata::default(),
                false,
            )
        })
        .collect();
    drop(browser.update(Message::ListSelectionChosen(PANE, only(2))));
    browser
}

fn only(item: usize) -> ListSelection {
    ListSelection {
        ranges: vec![item..item + 1],
        anchor: Some(item),
        cursor: Some(item),
    }
}

fn right_click(browser: &mut FileBrowser, chosen: ListSelection) {
    drop(browser.update(Message::MenuTargeted(PANE, None, chosen)));
}

fn chosen_path(browser: &FileBrowser) -> Option<&Path> {
    browser.tab().selected.as_deref()
}

#[test]
fn a_right_click_leaves_the_highlight_alone_and_rings_what_the_menu_is_for() {
    let mut browser = browser_with_item_two_chosen();
    right_click(&mut browser, only(4));
    assert_eq!(browser.list_selection(PANE).ranges, vec![2..3]);
    assert_eq!(browser.list_menu_target(PANE).ranges, vec![4..5]);
    // 菜单里的项都看选中的：开着时对着的是按到的那一个。
    assert_eq!(chosen_path(&browser), Some(Path::new("/workspace/item-4")));
}

#[test]
fn closing_the_menu_without_picking_anything_gives_the_choice_back() {
    let mut browser = browser_with_item_two_chosen();
    for pointed in [only(4), ListSelection::default()] {
        right_click(&mut browser, pointed);
        drop(browser.update(Message::FileMenuClosed));
        assert_eq!(browser.list_selection(PANE).ranges, vec![2..3]);
        assert_eq!(browser.list_selection(PANE).cursor, Some(2));
        assert!(browser.list_menu_target(PANE).ranges.is_empty());
        assert_eq!(chosen_path(&browser), Some(Path::new("/workspace/item-2")));
    }
}

#[test]
fn picking_from_the_menu_makes_its_target_the_choice() {
    let mut browser = browser_with_item_two_chosen();
    right_click(&mut browser, only(4));
    drop(browser.update(Message::FileMenuActed));
    drop(browser.update(Message::FileMenuClosed));
    assert_eq!(browser.list_selection(PANE).ranges, vec![4..5]);
    assert!(browser.list_menu_target(PANE).ranges.is_empty());
}

#[test]
fn a_right_click_elsewhere_while_the_menu_is_open_still_remembers_the_first_choice() {
    let mut browser = browser_with_item_two_chosen();
    right_click(&mut browser, only(4));
    right_click(&mut browser, only(5));
    assert_eq!(browser.list_menu_target(PANE).ranges, vec![5..6]);
    drop(browser.update(Message::FileMenuClosed));
    assert_eq!(browser.list_selection(PANE).ranges, vec![2..3]);
}

#[test]
fn a_right_click_on_one_of_the_chosen_is_for_all_of_them_and_rings_nothing() {
    let mut browser = browser_with_item_two_chosen();
    let several = ListSelection {
        ranges: vec![1..4],
        anchor: Some(1),
        cursor: Some(3),
    };
    drop(browser.update(Message::ListSelectionChosen(PANE, several.clone())));
    right_click(&mut browser, several);
    assert!(browser.list_menu_target(PANE).ranges.is_empty());
    assert_eq!(browser.tab().selected_paths.len(), 3);
}

/// 菜单开着时换了选中（别的程序让它定位到一个文件）：马上画成选中的，不然亮着的是一个、按删除删的是另一个；收起菜单
/// 也不把旧的选中盖回来。
#[test]
fn a_choice_made_while_the_menu_is_open_is_not_undone_by_closing_it() {
    let mut browser = browser_with_item_two_chosen();
    right_click(&mut browser, only(4));
    drop(browser.update(Message::ListSelectionChosen(PANE, only(0))));
    assert_eq!(browser.list_selection(PANE).ranges, vec![0..1]);
    assert!(browser.list_menu_target(PANE).ranges.is_empty());
    drop(browser.update(Message::FileMenuClosed));
    assert_eq!(browser.list_selection(PANE).ranges, vec![0..1]);
}
