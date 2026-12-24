use std::collections::HashSet;
use std::path::PathBuf;

use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use super::FileBrowser;
use crate::config;
use crate::model::BrowserLocation;
use crate::model::{
    BrowserPane, BrowserPaneId, BrowserPaneLayout, BrowserTab, PulledTab, SplitAxis, SplitRegion,
};

/// 浏览状态只存在于标签里，所以窗格/标签的任何生命周期操作之后，这些结构
/// 关系都必须成立：活动窗格存在、每个窗格的活动标签存在、标签 id 全局唯一。
fn assert_ownership_invariants(browser: &FileBrowser) {
    assert!(browser.pane_by_id(browser.active_pane_id()).is_some());
    for pane_id in browser.pane_layout.visible_pane_ids() {
        assert!(browser.pane_by_id(pane_id).is_some());
    }
    let mut tab_ids = HashSet::new();
    for pane in &browser.panes {
        assert!(pane.tabs.iter().any(|tab| tab.id == pane.active_tab_id));
        for tab in &pane.tabs {
            assert!(tab_ids.insert(tab.id), "tab id {} appears twice", tab.id);
        }
    }
}

fn tab_with_selection(id: usize, directory: &str, selected_name: &str) -> BrowserTab {
    let mut tab = BrowserTab::directory(id, PathBuf::from(directory));
    let selected = tab.current_directory().unwrap().join(selected_name);
    tab.entries = vec![DirectoryEntry::new(
        selected.clone(),
        FileKind::File,
        EntryMetadata::default(),
        false,
    )]
    .into();
    tab.selected_paths.insert(selected.clone());
    tab.selected = Some(selected);
    tab
}

fn browser_with_tabs(tabs: Vec<BrowserTab>) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.next_tab_id = tabs.iter().map(|tab| tab.id).max().unwrap_or(0) + 1;
    let pane = browser.pane_mut();
    pane.active_tab_id = tabs[0].id;
    pane.tabs = tabs;
    browser
}

fn selected_of(tab: &BrowserTab) -> Option<&PathBuf> {
    tab.selected.as_ref()
}

fn split_drag(tab_id: usize, region: SplitRegion) -> PulledTab {
    PulledTab {
        source_pane_id: BrowserPaneId::PRIMARY,
        tab_id,
        lands: Some(region),
    }
}

#[test]
fn switching_tabs_leaves_the_background_tab_state_untouched() {
    let mut browser = browser_with_tabs(vec![
        tab_with_selection(0, "/a", "x.txt"),
        tab_with_selection(1, "/b", "y.txt"),
    ]);
    let background_entries = browser.pane().tabs[0].entries.clone();

    drop(browser.select_tab(1));

    assert_eq!(
        browser.tab().current_directory().unwrap(),
        PathBuf::from("/b")
    );
    assert_eq!(selected_of(browser.tab()), Some(&PathBuf::from("/b/y.txt")));
    let background = &browser.pane().tabs[0];
    assert_eq!(selected_of(background), Some(&PathBuf::from("/a/x.txt")));
    assert!(background.entries.shares_entries_with(&background_entries));
    assert_ownership_invariants(&browser);

    drop(browser.select_tab(0));

    assert_eq!(selected_of(browser.tab()), Some(&PathBuf::from("/a/x.txt")));
    assert_eq!(
        selected_of(&browser.pane().tabs[1]),
        Some(&PathBuf::from("/b/y.txt"))
    );
    assert_ownership_invariants(&browser);
}

#[test]
fn closing_the_active_tab_activates_a_neighbor_and_keeps_the_others_state() {
    let mut browser = browser_with_tabs(vec![
        tab_with_selection(0, "/a", "x.txt"),
        tab_with_selection(1, "/b", "y.txt"),
        tab_with_selection(2, "/c", "z.txt"),
    ]);
    drop(browser.select_tab(1));

    drop(browser.close_tab(1));

    assert_eq!(browser.active_tab_id(), 0);
    assert_eq!(selected_of(browser.tab()), Some(&PathBuf::from("/a/x.txt")));
    let last = browser.pane().tabs.iter().find(|tab| tab.id == 2).unwrap();
    assert_eq!(selected_of(last), Some(&PathBuf::from("/c/z.txt")));
    assert_ownership_invariants(&browser);
}

#[test]
fn splitting_a_tab_off_moves_its_state_to_the_new_pane() {
    let mut browser = browser_with_tabs(vec![
        tab_with_selection(0, "/a", "x.txt"),
        tab_with_selection(1, "/b", "y.txt"),
    ]);
    browser.pulled_tab = Some(split_drag(1, SplitRegion::Right));

    drop(browser.drop_pulled_tab());

    assert_eq!(browser.panes.len(), 2);
    let source = browser.pane_by_id(BrowserPaneId::PRIMARY).unwrap();
    assert_eq!(source.tabs.len(), 1);
    assert_eq!(selected_of(source.tab()), Some(&PathBuf::from("/a/x.txt")));
    // 新窗格成为活动窗格，访问器读到的就是被拆出来的那个标签。
    assert_ne!(browser.active_pane_id(), BrowserPaneId::PRIMARY);
    assert_eq!(browser.active_tab_id(), 1);
    assert_eq!(selected_of(browser.tab()), Some(&PathBuf::from("/b/y.txt")));
    assert_ownership_invariants(&browser);
}

#[test]
fn splitting_the_only_tab_clones_it_without_sharing_mutable_state() {
    let mut browser = browser_with_tabs(vec![tab_with_selection(0, "/a", "x.txt")]);
    browser.pulled_tab = Some(split_drag(0, SplitRegion::Right));

    drop(browser.drop_pulled_tab());

    assert_eq!(browser.panes.len(), 2);
    let clone_pane_id = browser.active_pane_id();
    assert_ne!(clone_pane_id, BrowserPaneId::PRIMARY);
    assert_ne!(browser.active_tab_id(), 0);
    assert_eq!(selected_of(browser.tab()), Some(&PathBuf::from("/a/x.txt")));

    // 改动克隆出来的标签不能影响原窗格：两份状态各有各的所有者。
    browser.tab_mut().selected = None;
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/elsewhere"));
    let original = browser.pane_by_id(BrowserPaneId::PRIMARY).unwrap().tab();
    assert_eq!(original.current_directory().unwrap(), PathBuf::from("/a"));
    assert_eq!(selected_of(original), Some(&PathBuf::from("/a/x.txt")));
    assert_ownership_invariants(&browser);
}

/// 拉出来的标签：没分屏时停在边上才分、中间不分；分着时停在另一边是挪过去（它的标签条上也是），停在自己这边不动，
/// 停在上下两边是换个方向分。
#[test]
fn a_pulled_tab_lands_on_edges_and_on_the_other_pane() {
    let mut browser = browser_with_tabs(vec![
        tab_with_selection(0, "/a", "x.txt"),
        tab_with_selection(1, "/b", "y.txt"),
    ]);
    let area = browser.panes_area();
    let at = |x: f32, y: f32| {
        bennu_ui_types::Point::new(area.x + area.width * x, area.y + area.height * y)
    };
    let home = BrowserPaneId::PRIMARY;
    assert_eq!(browser.pulled_tab_lands_at(home, at(0.5, 0.5)), None);
    let right = browser.pulled_tab_lands_at(home, at(0.95, 0.5));
    assert_eq!(right, Some(SplitRegion::Right));

    drop(browser.update(crate::model::Message::TabPulled(home, 1, at(0.95, 0.5))));
    let landing = browser.pulled_tab_landing().expect("亮着右半边");
    assert!((landing.x - (area.x + area.width / 2.0)).abs() < 1.0);
    drop(browser.update(crate::model::Message::TabPullDropped));
    assert_eq!(browser.panes.len(), 2);
    assert!(browser.pulled_tab_landing().is_none());

    assert_eq!(browser.pulled_tab_lands_at(home, at(0.6, 0.5)), right);
    assert_eq!(browser.pulled_tab_lands_at(home, at(0.7, 0.01)), right);
    assert_eq!(browser.pulled_tab_lands_at(home, at(0.4, 0.5)), None);
    let below = browser.pulled_tab_lands_at(home, at(0.7, 0.95));
    assert_eq!(below, Some(SplitRegion::Bottom));
}

/// 窗格里只有一个标签时拉它：挪到另一边，空了的窗格收掉；停在上下两边，整个窗格换到那一边。都不多出一份。
#[test]
fn pulling_the_only_tab_of_a_pane_takes_the_pane_along() {
    let split = || {
        let mut browser = browser_with_tabs(vec![
            tab_with_selection(0, "/a", "x.txt"),
            tab_with_selection(1, "/b", "y.txt"),
        ]);
        browser.pulled_tab = Some(split_drag(1, SplitRegion::Right));
        drop(browser.drop_pulled_tab());
        browser
    };
    let tab_ids = |browser: &FileBrowser| -> Vec<Vec<usize>> {
        let ids = |pane: &BrowserPane| pane.tabs.iter().map(|tab| tab.id).collect();
        browser.panes.iter().map(ids).collect()
    };

    let mut browser = split();
    let right = browser.active_pane_id();
    browser.pulled_tab = Some(split_drag(0, SplitRegion::Right));
    drop(browser.drop_pulled_tab());
    assert_eq!(tab_ids(&browser), [[1, 0]]);
    assert_eq!(
        browser.pane_layout,
        BrowserPaneLayout::Single { active: right }
    );
    assert_eq!(selected_of(browser.tab()), Some(&PathBuf::from("/a/x.txt")));
    assert_ownership_invariants(&browser);

    let mut browser = split();
    browser.pulled_tab = Some(split_drag(0, SplitRegion::Bottom));
    drop(browser.drop_pulled_tab());
    assert_eq!(tab_ids(&browser), [[0], [1]]);
    assert_eq!(
        browser.pane_layout,
        BrowserPaneLayout::Split {
            axis: SplitAxis::Vertical,
            first: right,
            second: BrowserPaneId::PRIMARY,
            active: BrowserPaneId::PRIMARY,
            first_portion: 500,
        }
    );
    assert_ownership_invariants(&browser);
}

#[test]
fn merging_panes_moves_every_tab_with_its_state_into_the_target() {
    let mut browser = browser_with_tabs(vec![
        tab_with_selection(0, "/a", "x.txt"),
        tab_with_selection(2, "/c", "z.txt"),
    ]);
    browser.panes.push(BrowserPane::new(
        BrowserPaneId(1),
        tab_with_selection(1, "/b", "y.txt"),
    ));
    browser.pane_layout = BrowserPaneLayout::Split {
        axis: SplitAxis::Horizontal,
        first: BrowserPaneId::PRIMARY,
        second: BrowserPaneId(1),
        active: BrowserPaneId::PRIMARY,
        first_portion: 500,
    };
    drop(browser.select_tab(2));
    browser.activate_pane(BrowserPaneId(1));

    drop(browser.toggle_split_view());

    assert_eq!(browser.panes.len(), 1);
    assert_eq!(browser.active_pane_id(), BrowserPaneId(1));
    let merged = browser.pane();
    assert_eq!(
        merged.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(),
        vec![1, 0, 2]
    );
    assert_eq!(browser.active_tab_id(), 1, "正看着的标签不变");
    for (id, selected) in [(0, "/a/x.txt"), (1, "/b/y.txt"), (2, "/c/z.txt")] {
        let tab = merged.tabs.iter().find(|tab| tab.id == id).unwrap();
        assert_eq!(selected_of(tab), Some(&PathBuf::from(selected)));
    }
    assert_ownership_invariants(&browser);
}
