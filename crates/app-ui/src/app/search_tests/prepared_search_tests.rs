//! 点了搜索框、还没有东西可搜：筛选条开着，先选条件，看着的还是这个文件夹。

use super::*;
use crate::model::{NavigationMode, SearchFilterPick};

fn focused_search_box() -> FileBrowser {
    let mut browser = browser_for_search_tests(PathBuf::from("/workspace"));
    drop(browser.update(Message::SearchInputFocusChanged(true)));
    browser
}

#[test]
fn filters_can_be_chosen_before_anything_is_typed() {
    let mut browser = focused_search_box();
    let folder = browser.tab().current_directory().unwrap().to_path_buf();
    assert!(browser.open_search().is_some());

    let home = SearchFilterPick::Scope(SearchDirectoryScope::Home);
    drop(browser.update(Message::SearchFilterPicked(home)));
    drop(browser.update(Message::SearchSubmitted));
    assert_eq!(
        browser.tab().current_directory(),
        Some(folder.as_path()),
        "只定了在哪儿找，还没有要找的"
    );

    // 点筛选按钮时搜索框没了焦点。
    drop(browser.update(Message::SearchInputFocusChanged(false)));
    drop(browser.update(Message::SearchEntryTypeToggled(
        SearchEntryTypePreset::Images,
    )));
    let search = browser.active_search().expect("选了类型就够搜了");
    let query = search.run.active_query.as_ref().expect("马上搜");
    assert_eq!(
        query.scope,
        SearchScope::Directory(browser.home_dir.clone())
    );
    assert!(search
        .filters
        .entry_type_is_selected(SearchEntryTypePreset::Images));

    drop(browser.update(Message::SearchWorkspaceClosed));
    assert_eq!(browser.tab().current_directory(), Some(folder.as_path()));
    assert!(browser.open_search().is_none());
}

#[test]
fn typing_keeps_what_was_chosen_before() {
    let mut browser = focused_search_box();
    let home = SearchFilterPick::Scope(SearchDirectoryScope::Home);
    drop(browser.update(Message::SearchFilterPicked(home)));

    drop(browser.update(Message::SearchInputChanged("report".to_owned())));

    let search = browser.active_search().expect("打了字就进搜索");
    assert_eq!(search.input, "report");
    assert_eq!(search.root.selected_scope(), SearchDirectoryScope::Home);
}

#[test]
fn an_unused_search_goes_away_when_closed_or_when_the_tab_goes_elsewhere() {
    let mut browser = focused_search_box();
    drop(browser.handle_escape_shortcut());
    assert!(browser.open_search().is_none());

    drop(browser.update(Message::SearchInputFocusChanged(true)));
    assert!(browser.open_search().is_some());
    let elsewhere = tempdir().unwrap();
    drop(browser.navigate_to(
        elsewhere.path().to_path_buf(),
        NavigationMode::RecordHistory,
    ));
    assert!(browser.open_search().is_none());

    browser.tab_mut().location = BrowserLocation::Trash;
    drop(browser.update(Message::SearchInputFocusChanged(true)));
    assert!(browser.open_search().is_none(), "回收站里不能搜");
}
