use std::collections::HashSet;
use std::path::PathBuf;

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use futures::StreamExt;

use super::task_driving_tests::drive;
use super::FileBrowser;
use crate::config;
use crate::model::BrowserLocation;
use crate::model::{
    BrowserPane, BrowserPaneId, BrowserPaneLayout, BrowserTab, DirectoryCollectionPhase, Message,
    PulledTab, SplitAxis, SplitRegion,
};
use crate::task::{Action, Task};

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

/// 拉到一半用键盘把它关了：松手也没有东西可放，亮着的那半边跟着收掉。
#[test]
fn closing_a_pulled_tab_puts_out_the_landing() {
    let mut browser = browser_with_tabs(vec![
        tab_with_selection(0, "/a", "x.txt"),
        tab_with_selection(1, "/b", "y.txt"),
    ]);
    let home = BrowserPaneId::PRIMARY;
    let area = browser.panes_area();
    let right = bennu_ui_types::Point::new(area.x + area.width * 0.95, area.y + area.height / 2.0);
    drop(browser.update(crate::model::Message::TabPulled(home, 1, right)));
    assert!(browser.pulled_tab_landing().is_some());
    drop(browser.update(crate::model::Message::TabCloseRequested(home, 1)));
    assert!(browser.pulled_tab_landing().is_none());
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

/// 活做完要交回来的消息，都还在路上。
async fn answers_of(task: Task<Message>) -> Vec<Message> {
    let actions = task.into_stream().expect("有要读的");
    let answers = actions.filter_map(|action| async {
        match action {
            Action::Output(message) => Some(message),
            Action::Request(_) => None,
        }
    });
    answers.collect().await
}

/// 把活动窗格唯一的标签拉到左边的窗格里。
fn pull_only_tab_left(browser: &mut FileBrowser) -> Task<Message> {
    browser.pulled_tab = Some(PulledTab {
        source_pane_id: browser.active_pane_id(),
        tab_id: browser.active_tab_id(),
        lands: Some(SplitRegion::Left),
    });
    browser.drop_pulled_tab()
}

/// 标签拆出去的时候正读着：新窗格接着把它读完，原来那边补上来的（从没点开过的）也读出来，都不停在「正在加载」。
#[tokio::test]
async fn both_panes_read_what_they_show_after_a_tab_is_pulled_out() {
    let folder = tempfile::tempdir().unwrap();
    let directories = ["a", "b"].map(|name| folder.path().join(name));
    for directory in &directories {
        std::fs::create_dir(directory).unwrap();
        std::fs::write(directory.join("inside.txt"), "").unwrap();
    }
    let [reading, never_shown] = directories;
    let mut browser = browser_with_tabs(vec![
        BrowserTab::directory(0, reading.clone()),
        BrowserTab::directory(1, never_shown.clone()),
    ]);
    let unfinished = browser.reload_current();
    browser.pulled_tab = Some(split_drag(0, SplitRegion::Right));
    let pulled = browser.drop_pulled_tab();
    drive(&mut browser, Task::batch([unfinished, pulled])).await;

    let shown: Vec<_> = (browser.panes.iter())
        .map(|pane| (pane.tab().current_directory().unwrap(), pane.tab()))
        .collect();
    assert_eq!(shown[0].0, never_shown);
    assert_eq!(shown[1].0, reading);
    for (directory, tab) in shown {
        assert_eq!(
            tab.directory_collection_phase,
            DirectoryCollectionPhase::Ready
        );
        let entries: Vec<_> = tab.entries.iter().map(|entry| entry.path()).collect();
        assert_eq!(entries, [directory.join("inside.txt")]);
    }
}

/// 窗格里就一个标签时拆出去的是一份副本：副本自己读，原件正读着的展开的文件夹照样读完。
#[tokio::test]
async fn a_copied_tab_does_not_stop_what_the_original_is_reading() {
    let folder = tempfile::tempdir().unwrap();
    let child = folder.path().join("child");
    std::fs::create_dir(&child).unwrap();
    std::fs::write(child.join("inside.txt"), "").unwrap();
    let tab = BrowserTab::directory(0, folder.path().to_path_buf());
    let mut browser = browser_with_tabs(vec![tab]);
    let task = browser.reload_current();
    drive(&mut browser, task).await;
    let unfinished = browser.toggle_list_directory(BrowserPaneId::PRIMARY, child.clone());
    browser.pulled_tab = Some(split_drag(0, SplitRegion::Right));
    let pulled = browser.drop_pulled_tab();
    drive(&mut browser, Task::batch([unfinished, pulled])).await;

    assert_eq!(browser.panes.len(), 2);
    for pane in &browser.panes {
        let expanded = &pane.tab().expanded_directories[&child];
        assert!(expanded.status.has_listing(), "{:?}", expanded.status);
        assert_eq!(expanded.entries.len(), 1);
    }
}

/// 窗格收掉以后，它发起的读取都了结：还在读的停下，读好了还在路上的（读成的、读不了的）没有谁要了。
#[tokio::test]
async fn closing_a_pane_ends_every_read_it_started() {
    let closings: [fn(&mut FileBrowser); 3] = [
        |browser| drop(browser.close_tab(browser.active_tab_id())),
        |browser| {
            drop(browser.focus_other_pane());
            drop(browser.toggle_split_view());
        },
        |browser| drop(pull_only_tab_left(browser)),
    ];
    for close in closings {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("folder");
        let inside = folder.join("inside");
        std::fs::create_dir_all(&inside).unwrap();
        let mut browser = browser_with_tabs(vec![tab_with_selection(0, "/a", "x.txt")]);
        let split = browser.open_directory_in_split(folder.clone(), SplitAxis::Horizontal);
        drive(&mut browser, split).await;
        let pane_id = browser.active_pane_id();
        drop(browser.toggle_list_directory(pane_id, inside.clone()));

        let read = browser.reload_current();
        let mut answers = answers_of(read).await;
        std::fs::remove_dir_all(&folder).unwrap();
        let failed = browser.reload_current();
        answers.extend(answers_of(failed).await);
        let reading = [
            browser.pane().directory_load_cancel.clone().unwrap(),
            browser.tab().expanded_directories[&inside]
                .load_cancel
                .clone()
                .unwrap(),
        ];
        close(&mut browser);

        assert!(browser.pane_by_id(pane_id).is_none());
        for answer in answers {
            drop(browser.update(answer));
        }
        assert!(reading.iter().all(|reading| reading.is_cancelled()));
        assert_ownership_invariants(&browser);
    }
}

/// 还在读的标签拉到另一边，原来的窗格收掉了：由现在的窗格接着读完，不停在「正在加载」。
#[tokio::test]
async fn a_tab_pulled_over_while_loading_is_read_by_its_new_pane() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("note.txt"), []).unwrap();
    let mut browser = browser_with_tabs(vec![tab_with_selection(0, "/a", "x.txt")]);
    let folder = directory.path().to_path_buf();
    drop(browser.open_directory_in_split(folder, SplitAxis::Horizontal));

    let pulled = pull_only_tab_left(&mut browser);
    drive(&mut browser, pulled).await;

    assert_eq!(browser.panes.len(), 1);
    assert!(!browser.tab().directory_collection_phase.is_discovering());
    assert_eq!(browser.tab().entries.len(), 1);
}
