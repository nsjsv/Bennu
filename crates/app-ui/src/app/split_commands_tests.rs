use std::path::{Path, PathBuf};

use bennu_ui_types::keyboard::{key, Key, Modifiers};

use super::FileBrowser;
use crate::config;
use crate::model::{BrowserLocation, BrowserPaneLayout, BrowserViewMode, HistoryEntry};

fn browser_in(directory: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(directory.to_path_buf());
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    browser
}

fn press(browser: &mut FileBrowser, key: Key, modifiers: Modifiers) {
    drop(browser.handle_keyboard_key_pressed(key.clone(), key, modifiers));
}

fn f(number: u8) -> Key {
    Key::Named(match number {
        3 => key::Named::F3,
        _ => unreachable!("only F3 is pressed directly here"),
    })
}

fn tab_count(browser: &FileBrowser) -> usize {
    browser.panes.iter().map(|pane| pane.tabs.len()).sum()
}

#[test]
fn f3_splits_the_current_folder_and_merges_back_without_losing_tabs() {
    let mut browser = browser_in(Path::new("/workspace"));
    let pane = browser.active_pane_id();
    drop(browser.select_browser_view_mode(pane, BrowserViewMode::List));

    press(&mut browser, f(3), Modifiers::default());
    assert!(matches!(
        browser.pane_layout,
        BrowserPaneLayout::Split { .. }
    ));
    assert_eq!(
        browser.tab().location,
        BrowserLocation::Directory(PathBuf::from("/workspace"))
    );
    assert_eq!(browser.tab().chosen_view_mode(), BrowserViewMode::List);
    let right_side = browser.active_pane_id();

    // 右边再开一个标签页，再切回左边合并：右边的两个标签页都并过来，当前标签页不变。
    press(&mut browser, Key::Character("t".into()), Modifiers::CTRL);
    press(&mut browser, f(3), Modifiers::CTRL);
    assert_ne!(browser.active_pane_id(), right_side);
    let left_tab = browser.pane().active_tab_id;

    press(&mut browser, f(3), Modifiers::default());
    assert!(matches!(
        browser.pane_layout,
        BrowserPaneLayout::Single { .. }
    ));
    assert_eq!(browser.panes.len(), 1);
    assert_eq!(tab_count(&browser), 3);
    assert_eq!(browser.pane().active_tab_id, left_tab);
}

/// 分了屏又合回来，中间什么也没做：和没分过一样，不多出一个一样的标签。站在哪一侧合都行。
#[test]
fn splitting_and_merging_back_leaves_what_was_there() {
    for back_to_the_first in [false, true] {
        let mut browser = browser_in(Path::new("/workspace"));
        press(&mut browser, Key::Character("t".into()), Modifiers::CTRL);
        let elsewhere = BrowserLocation::Directory(PathBuf::from("/elsewhere"));
        browser.tab_mut().back_stack = vec![HistoryEntry::Directory("/elsewhere".into())];
        let before: Vec<usize> = browser.pane().tabs.iter().map(|tab| tab.id).collect();
        let shown = browser.pane().active_tab_id;

        press(&mut browser, f(3), Modifiers::default());
        if back_to_the_first {
            press(&mut browser, f(3), Modifiers::CTRL);
        }
        press(&mut browser, f(3), Modifiers::default());

        let after: Vec<usize> = browser.pane().tabs.iter().map(|tab| tab.id).collect();
        assert_eq!((browser.panes.len(), after), (1, before));
        assert_eq!(browser.pane().active_tab_id, shown);

        // 那边去过别处的就是自己开着的了，并过来。
        press(&mut browser, f(3), Modifiers::default());
        browser.tab_mut().location = elsewhere;
        press(&mut browser, f(3), Modifiers::default());
        assert_eq!(tab_count(&browser), 3);
    }
}

/// 显不显示隐藏文件是两侧共用的规则：在哪一侧改，两侧都按新规则重读。两侧看着同一个文件夹时，它的排序也一样。
#[test]
fn listing_rule_changes_reload_both_sides_of_the_split() {
    let mut browser = browser_in(Path::new("/workspace"));
    drop(browser.open_directory_in_split(
        PathBuf::from("/elsewhere"),
        crate::model::SplitAxis::Horizontal,
    ));
    let generations = |browser: &FileBrowser| {
        browser
            .pane_layout
            .visible_pane_ids()
            .into_iter()
            .map(|pane_id| {
                browser
                    .pane_by_id(pane_id)
                    .unwrap()
                    .directory_load_generation
            })
            .collect::<Vec<_>>()
    };
    let all_reloaded = |before: &[u64], after: &[u64]| {
        before.len() == 2
            && before
                .iter()
                .zip(after)
                .all(|(before, after)| after > before)
    };

    let before = generations(&browser);
    drop(browser.toggle_show_hidden_files());
    let after_hidden = generations(&browser);
    assert!(all_reloaded(&before, &after_hidden));
    for pane_id in browser.pane_layout.visible_pane_ids() {
        assert!(
            browser
                .listing_options(pane_id, Path::new("/tmp"))
                .include_hidden
        );
    }

    let active = browser.active_pane_id();
    for pane in &mut browser.panes {
        pane.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    }
    drop(browser.select_list_sort_column(active, crate::model::ListColumnKind::Size));
    assert!(all_reloaded(&after_hidden, &generations(&browser)));
}

/// 另一侧开着分栏时，放进它地址栏写着的那一栏，不是最左边那一栏的文件夹。
#[test]
fn files_sent_across_land_in_the_column_the_other_side_shows() {
    let mut browser = browser_in(Path::new("/workspace"));
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.tab_mut().deepest_open_column_directory = Some(PathBuf::from("/workspace/photos/2026"));
    let elsewhere = PathBuf::from("/elsewhere");
    drop(browser.open_directory_in_split(elsewhere, crate::model::SplitAxis::Horizontal));

    let landing = browser
        .other_pane_landing()
        .expect("the other side shows a folder");

    assert_eq!(landing.directory, Path::new("/workspace/photos/2026"));
}
