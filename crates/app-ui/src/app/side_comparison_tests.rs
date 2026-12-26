use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bennu_ui_types::keyboard::{key, Key, Modifiers};

use super::*;
use crate::app::task_driving_tests::drive;
use crate::model::{BrowserViewMode, NavigationMode, SplitAxis};
use crate::shortcuts::ShortcutAction;

fn write(path: &Path, content: &str, seconds_ago: u64) {
    std::fs::write(path, content).unwrap();
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(seconds_ago))
        .unwrap();
}

/// 左边看着 `left`，右边（正用着的）看着 `right`。
async fn split_between(left: &Path, right: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.tab_mut().choose_view_mode(BrowserViewMode::List);
    let load = browser.navigate_to(left.to_path_buf(), NavigationMode::RecordHistory);
    drive(&mut browser, load).await;
    let split = browser.open_directory_in_split(right.to_path_buf(), SplitAxis::Horizontal);
    drive(&mut browser, split).await;
    browser
}

async fn compare(browser: &mut FileBrowser) {
    let f2 = Key::Named(key::Named::F2);
    let compared = browser.handle_keyboard_key_pressed(f2.clone(), f2, Modifiers::SHIFT);
    drive(browser, compared).await;
}

/// 正用着的那一侧、另一侧选中的名字。
fn chosen(browser: &FileBrowser) -> [Vec<String>; 2] {
    let other = browser.other_pane_id().expect("分着屏");
    [browser.active_pane_id(), other].map(|pane| {
        let paths = browser.pane_tab(pane).selected_paths.iter();
        let name = |path: &Path| path.file_name().unwrap().to_str().unwrap().to_owned();
        let mut names: Vec<_> = paths.map(name).collect();
        names.sort();
        names
    })
}

fn two_folders(root: &Path) -> (PathBuf, PathBuf) {
    let (left, right) = (root.join("左"), root.join("右"));
    std::fs::create_dir(&left).unwrap();
    std::fs::create_dir(&right).unwrap();
    write(&left.join("都有"), "same", 500);
    std::fs::copy(left.join("都有"), right.join("都有")).unwrap();
    write(&right.join("都有"), "same", 500);
    write(&left.join("左边新"), "new", 100);
    write(&right.join("左边新"), "old", 300);
    write(&right.join("右边多的"), "extra", 100);
    (left, right)
}

/// 选中的正好是要补到另一侧的：两侧各复制过去以后，再比就一样了。
#[tokio::test]
async fn copying_what_was_selected_across_makes_both_sides_the_same() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let (left, right) = two_folders(&root);
    let mut browser = split_between(&left, &right).await;

    compare(&mut browser).await;

    assert_eq!(chosen(&browser), [vec!["右边多的"], vec!["左边新"]]);
    // 正用着的一侧选中的那个就是接着要动的：它拿到焦点。
    assert_eq!(browser.tab().selected, Some(right.join("右边多的")));

    let across = browser.invoke_shortcut(ShortcutAction::CopyToOtherPane);
    drive(&mut browser, across).await;
    std::fs::copy(left.join("左边新"), right.join("左边新")).unwrap();
    let newer = std::fs::metadata(left.join("左边新")).unwrap().modified();
    let copied = std::fs::File::options()
        .write(true)
        .open(right.join("左边新"))
        .unwrap();
    copied.set_modified(newer.unwrap()).unwrap();
    let refreshed = browser.reload_visible_panes();
    drive(&mut browser, refreshed).await;
    compare(&mut browser).await;

    assert_eq!(chosen(&browser), [Vec::<String>::new(), Vec::new()]);
}

/// 比的时候有一侧去了别处，那边的结果说的不是现在看着的，两侧的选中都不动。
#[tokio::test]
async fn a_comparison_of_folders_no_longer_shown_selects_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let (left, right) = two_folders(&root);
    let mut browser = split_between(&left, &right).await;

    let compared = browser.compare_sides();
    let away = browser.navigate_to(left.clone(), NavigationMode::RecordHistory);
    drive(&mut browser, away).await;
    drive(&mut browser, compared).await;

    assert_eq!(chosen(&browser), [Vec::<String>::new(), Vec::new()]);
}

#[tokio::test]
async fn one_folder_alone_has_nothing_to_compare_with() {
    let folder = tempfile::tempdir().unwrap();
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    let load = browser.navigate_to(folder.path().to_path_buf(), NavigationMode::RecordHistory);
    drive(&mut browser, load).await;

    assert!(browser.comparable_sides().is_none());
    drop(browser.compare_sides());

    assert!(browser.action_hint.is_some(), "it says what is missing");
}
