//! 列表的项：组头不算一项，展开的文件夹、它的状态行、传入中的占位各算一项。项和行、条目、选中、键来回
//! 换都换得回来。

use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use tondo_ui::{Branch, Fold, Unfolded};

use super::super::super::stripe_index_tests::{
    browser_with_entries, directory_entry, expanded, file_entry,
};
use super::super::ListTransferRow;
use super::{ItemKey, ItemKeys};
use crate::app::FileBrowser;
use crate::model::{
    BrowserPaneId, ExpandedDirectoryStatus, FileGroupingMode, ListSelection, Message,
};
use crate::transfer_placeholders::announce_copies;

const PANE: BrowserPaneId = BrowserPaneId::PRIMARY;

/// 按类型分组的根层（文件夹在前，没有组头），读不了的 docs 和展开了的 project 都在原地展开着：
/// docs、（读不了）、project、x.rs、y.rs ｜ 一组 ｜ 另一组。
fn grouped_and_open() -> FileBrowser {
    let mut browser = browser_with_entries(
        vec![
            directory_entry("/workspace/docs"),
            directory_entry("/workspace/project"),
            file_entry("/workspace/a.png"),
            file_entry("/workspace/b.txt"),
            file_entry("/workspace/c.png"),
        ],
        FileGroupingMode::Kind,
    );
    let tab = browser.tab_mut();
    tab.expanded_directories.insert(
        PathBuf::from("/workspace/docs"),
        expanded(Vec::new(), ExpandedDirectoryStatus::Error),
    );
    tab.expanded_directories.insert(
        PathBuf::from("/workspace/project"),
        expanded(
            vec![
                file_entry("/workspace/project/x.rs"),
                file_entry("/workspace/project/y.rs"),
            ],
            ExpandedDirectoryStatus::Loaded,
        ),
    );
    browser
}

#[test]
fn list_items_are_the_rows_without_group_headers() {
    let browser = grouped_and_open();
    let pane = browser.pane_view(PANE).unwrap();
    let items = browser.list_items(PANE);

    let rows: Vec<usize> = (0..items.item_count())
        .map(|item| items.item_row(item))
        .collect();
    let headers = (0..items.len())
        .filter(|row| {
            matches!(
                items.row(pane, *row),
                Some(ListTransferRow::GroupHeader { .. })
            )
        })
        .count();
    assert_eq!(headers, 2);
    assert_eq!(rows.len() + headers, items.len());
    assert!(rows.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(rows.iter().all(|row| !matches!(
        items.row(pane, *row),
        Some(ListTransferRow::GroupHeader { .. })
    )));

    assert_eq!(*items.inert_items(), [1..2], "docs 下面那句「读不了」");

    let groups = items.item_groups("Folders");
    assert_eq!(groups[0], ("Folders".to_owned(), 5));
    assert_eq!(groups.len(), 3);
    assert_eq!(
        groups.iter().map(|(_, count)| count).sum::<usize>(),
        items.item_count()
    );

    let branch = |item| items.item_branch(pane, item);
    let (open, leaf) = (Fold::Open, Fold::Leaf);
    assert_eq!(
        branch(0),
        Branch {
            depth: 0,
            fold: open
        }
    );
    assert_eq!(
        branch(1),
        Branch {
            depth: 1,
            fold: leaf
        }
    );
    assert_eq!(
        branch(2),
        Branch {
            depth: 0,
            fold: open
        }
    );
    assert_eq!(
        branch(3),
        Branch {
            depth: 1,
            fold: leaf
        }
    );
    assert_eq!(
        branch(5),
        Branch {
            depth: 0,
            fold: leaf
        }
    );
}

/// 图标网格按「第几项下面有几项」把展开着的排到那一行下面：状态行算一项，更深的算在每一层上面，收着的、还在读的没有。
#[test]
fn an_open_folder_reports_everything_laid_out_under_it() {
    let mut browser = grouped_and_open();
    let unfolded = |browser: &FileBrowser| browser.list_items(PANE).unfolded().to_vec();
    let open = |item, len| Unfolded { item, len };
    assert_eq!(unfolded(&browser), [open(0, 1), open(2, 2)]);

    let project = PathBuf::from("/workspace/project");
    let source = directory_entry("/workspace/project/src");
    let deeper = expanded(
        vec![file_entry("/workspace/project/src/main.rs")],
        ExpandedDirectoryStatus::Loaded,
    );
    let directories = &mut browser.tab_mut().expanded_directories;
    directories.insert(
        project.clone(),
        expanded(
            vec![source.clone(), file_entry("/workspace/project/x.rs")],
            ExpandedDirectoryStatus::Loaded,
        ),
    );
    directories.insert(source.path().to_path_buf(), deeper);
    assert_eq!(unfolded(&browser), [open(0, 1), open(2, 3), open(3, 1)]);

    let directories = &mut browser.tab_mut().expanded_directories;
    directories.remove(&project);
    directories
        .get_mut(&PathBuf::from("/workspace/docs"))
        .unwrap()
        .status = ExpandedDirectoryStatus::Loading;
    assert_eq!(unfolded(&browser), []);
}

/// 选中的几段在状态行两边、伸进分组（组里的顺序和读出来的条目顺序不一样）：读回来还是同样几项。
#[test]
fn a_list_selection_over_groups_and_open_folders_reads_back_as_the_same_items() {
    let mut browser = grouped_and_open();
    let first_group = browser.list_items(PANE).item_groups("Folders")[1].1;
    let grouped_end = 5 + first_group;
    let chosen = ListSelection {
        ranges: vec![0..1, 4..grouped_end],
        anchor: Some(4),
        cursor: Some(grouped_end - 1),
    };

    drop(browser.update(Message::ListSelectionChosen(PANE, chosen)));

    let read = browser.list_selection(PANE);
    let expected: Vec<Range<usize>> = vec![0..1, 4..grouped_end];
    assert_eq!(read.ranges, expected);
    assert_eq!((read.anchor, read.cursor), (Some(4), Some(grouped_end - 1)));
    let pane = browser.pane_view(PANE).unwrap();
    let items = browser.list_items(PANE);
    let mut paths: Vec<PathBuf> = expected
        .into_iter()
        .flatten()
        .map(|item| items.item_path(pane, item).to_path_buf())
        .collect();
    let mut selected: Vec<PathBuf> = browser
        .tab()
        .selected_paths
        .iter()
        .map(PathBuf::from)
        .collect();
    paths.sort();
    selected.sort();
    assert_eq!(selected, paths);

    // 全选（列表去掉了状态行）：一段跨过两个组头。
    let count = items.item_count();
    let everything = ListSelection {
        ranges: vec![0..1, 2..count],
        anchor: None,
        cursor: None,
    };
    drop(browser.update(Message::ListSelectionChosen(PANE, everything)));
    assert_eq!(browser.list_selection(PANE).ranges, vec![0..1, 2..count]);
    assert_eq!(browser.tab().selected_paths.len(), count - 1);
}

/// 每一项的键都认回它自己；状态行按它的文件夹认，文件夹收起来就没有了，后面的项跟着往前挪。正在传进来的按落地后的
/// 路径认，落地了还是那一项。
#[test]
fn each_list_item_is_found_again_by_its_key() {
    let mut browser = grouped_and_open();
    let incoming = ["m.txt", "n.txt", "project/w.rs"].map(|name| format!("/workspace/{name}"));
    announce_copies(
        &mut browser.operation_queue,
        &incoming.each_ref().map(String::as_str),
    );
    let layout = browser.list_items(PANE);
    let keys = ItemKeys::new(Rc::clone(&layout), browser.pane_view(PANE).unwrap());
    for item in 0..layout.item_count() {
        assert_eq!(keys.position(&keys.key(item)), Some(item), "第 {item} 项");
    }
    let status = ItemKey::Status(PathBuf::from("/workspace/docs"));
    assert_eq!(keys.key(1), status);
    let waiting = incoming.map(|path| keys.position(&ItemKey::Entry(PathBuf::from(path))));
    let [m, n, w] = waiting.map(|item| item.expect("占位也是一项"));
    assert_eq!((w, n), (3, m + 1));
    assert_eq!(*layout.inert_items(), [1..2, 3..4, m..n + 1]);

    let listed = browser.tab().entries.iter().cloned();
    let landed = listed.chain([file_entry("/workspace/m.txt")]).collect();
    browser.tab_mut().entries = landed;
    browser.compute_root_groups_now();
    let tab = browser.tab_mut();
    tab.expanded_directories
        .remove(&PathBuf::from("/workspace/docs"));
    let layout = browser.list_items(PANE);
    let collapsed = ItemKeys::new(Rc::clone(&layout), browser.pane_view(PANE).unwrap());
    assert_eq!(collapsed.position(&status), None);
    assert_eq!(collapsed.position(&keys.key(2)), Some(1));
    assert_eq!(collapsed.position(&keys.key(m)), Some(m - 1));
    assert_eq!(*layout.inert_items(), [2..3, n - 1..n]);
}
