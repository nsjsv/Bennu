use std::path::PathBuf;

use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use crate::app::task_driving_tests::plan_now;
use crate::app::FileBrowser;
use crate::config;
use crate::model::{
    BrowserLocation, BrowserViewMode, DirectoryCollectionPhase, DirectoryOrderPhase,
    ExpandedDirectory, ExpandedDirectoryStatus, FileGroupingMode,
};

fn entry(path: &str, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(PathBuf::from(path), kind, EntryMetadata::default(), false)
}

/// `/work` 里有两个文件夹和三个文件，`/work/a` 开着。
fn browser_in(view_mode: BrowserViewMode) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let tab = browser.tab_mut();
    tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
    tab.location = BrowserLocation::Directory(PathBuf::from("/work"));
    tab.choose_view_mode(view_mode);
    tab.entries = vec![
        entry("/work/a", FileKind::Directory),
        entry("/work/b.zip", FileKind::Directory),
        entry("/work/c.txt", FileKind::File),
        entry("/work/d.png", FileKind::File),
        entry("/work/e.txt", FileKind::File),
    ]
    .into();
    let inside = vec![
        entry("/work/a/1.txt", FileKind::File),
        entry("/work/a/2.tar.gz", FileKind::File),
    ];
    tab.expanded_directories.insert(
        PathBuf::from("/work/a"),
        ExpandedDirectory {
            entries: inside.into(),
            listing_source: None,
            status: ExpandedDirectoryStatus::Loaded,
            load_generation: 0,
            load_cancel: None,
            directory_order_phase: DirectoryOrderPhase::Ready {
                field: file_core::SortField::Name,
                direction: file_core::SortDirection::Ascending,
            },
        },
    );
    browser
}

fn choose(browser: &mut FileBrowser, paths: &[&str]) {
    browser.select_path(PathBuf::from(paths[0]));
    let chosen = &mut browser.tab_mut().selected_paths;
    chosen.extend(paths[1..].iter().map(PathBuf::from));
}

#[test]
fn what_is_chosen_is_worked_on_in_the_order_it_is_shown() {
    for view_mode in [
        BrowserViewMode::List,
        BrowserViewMode::Icons,
        BrowserViewMode::Columns,
    ] {
        let mut browser = browser_in(view_mode);
        choose(
            &mut browser,
            &[
                "/work/e.txt",
                "/work/a/2.tar.gz",
                "/work/c.txt",
                "/work/a",
                "/work/a/1.txt",
            ],
        );

        let shown = [
            "/work/a",
            "/work/a/1.txt",
            "/work/a/2.tar.gz",
            "/work/c.txt",
            "/work/e.txt",
        ]
        .map(PathBuf::from);
        assert_eq!(browser.operation_targets().paths(), shown, "{view_mode:?}");
        assert_eq!(browser.operation_targets().len(), shown.len());
    }
}

#[test]
fn grouped_entries_are_worked_on_group_by_group() {
    let mut browser = browser_in(BrowserViewMode::List);
    browser.user_config.file_grouping = FileGroupingMode::Kind;
    browser.compute_root_groups_now();
    choose(&mut browser, &["/work/c.txt", "/work/d.png", "/work/e.txt"]);

    let shown = browser.operation_targets().paths();
    let picture = shown.iter().position(|path| path.ends_with("d.png"));
    assert_eq!(shown.len(), 3);
    assert_ne!(picture, Some(1), "图片夹在两个文本中间：没按组排 {shown:?}");
}

#[test]
fn a_listing_scrolled_out_of_the_selection_leaves_only_the_focused_entry() {
    let mut browser = browser_in(BrowserViewMode::List);
    // 选着的已经不在列表里：对焦点那一个动手。
    browser.focus_path(PathBuf::from("/work/c.txt"));
    let chosen = &mut browser.tab_mut().selected_paths;
    chosen.extend([PathBuf::from("/work/gone.txt")]);

    assert_eq!(
        browser.operation_targets().paths(),
        [PathBuf::from("/work/c.txt")]
    );
}

#[test]
fn the_traits_say_what_the_chosen_entries_are_together() {
    let mut browser = browser_in(BrowserViewMode::List);

    // 名字像压缩包的文件夹不是压缩包。
    choose(&mut browser, &["/work/b.zip", "/work/c.txt"]);
    let traits = browser.selection_traits();
    assert_eq!(traits.count, 2);
    assert!(traits.same_folder && traits.some_local);
    assert!(!traits.some_archives && !traits.some_convertible && !traits.some_on_network);
    assert_eq!(traits.types.len(), 2);

    // 只是多选了几个（没有别的通知），问到的就是新的。
    let chosen = &mut browser.tab_mut().selected_paths;
    chosen.extend(["/work/a/2.tar.gz", "/work/d.png", "/work/e.txt"].map(PathBuf::from));
    let traits = browser.selection_traits();
    assert_eq!(traits.count, 5);
    assert!(!traits.same_folder && traits.some_archives && traits.some_convertible);
    assert_eq!(traits.types.len(), 4, "同一种类型只算一次");
}

/// 展开着的文件夹连同里面的一起选中：文件夹整个搬走以后里面的路径就没了，不能再单独做一遍。
#[test]
fn a_folder_chosen_with_what_is_inside_goes_once() {
    let mut browser = browser_in(BrowserViewMode::List);
    choose(
        &mut browser,
        &[
            "/work/a",
            "/work/a/1.txt",
            "/work/a/2.tar.gz",
            "/work/c.txt",
        ],
    );
    let once = ["/work/a", "/work/c.txt"].map(PathBuf::from);

    let trashing = browser.trash_selected();
    plan_now(&mut browser, trashing);
    assert!(matches!(
        &*browser.operation_queue.tasks()[0].operation,
        file_operations::QueuedFileOperation::Trash { paths } if *paths == once
    ));

    let _ = browser.move_selected();
    let batch = browser.clipboard_batch.as_ref().unwrap();
    assert_eq!(batch.selection().paths, once);
}
