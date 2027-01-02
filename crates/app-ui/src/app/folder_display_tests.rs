use std::path::{Path, PathBuf};

use bennu_state::{DisplayScope, StoredFolderDisplay};
use file_core::{DirectoryEntry, EntryMetadata, FileKind, SortDirection, SortField};

use super::FileBrowser;
use crate::config;
use crate::context_menu_rows::{MenuRow, MenuRowKind};
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserViewMode, DirectoryCollectionPhase, DirectoryOrderPhase,
    ExpandedDirectory, ExpandedDirectoryStatus, FileGroupingMode, FolderDisplay,
    FolderDisplayMessage, ListColumnKind, ListDirectorySummary, ListSortPreference, NavigationMode,
    RememberedPlace, SearchWorkspaceSessionId, SearchWorkspaceState, SortChoice, SplitAxis,
};

const NAME: ListSortPreference = ListSortPreference {
    field: SortField::Name,
    direction: SortDirection::Ascending,
};
const LARGEST_FIRST: ListSortPreference = ListSortPreference {
    field: SortField::Size,
    direction: SortDirection::Descending,
};

/// `/work` 里开着 `/work/inner`：列表里是展开的子文件夹，分栏里是右边一栏。
fn browser_in(view_mode: BrowserViewMode) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let tab = browser.tab_mut();
    tab.location = BrowserLocation::Directory(PathBuf::from("/work"));
    tab.choose_view_mode(view_mode);
    tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
    tab.entries = vec![DirectoryEntry::new(
        PathBuf::from("/work/inner"),
        FileKind::Directory,
        EntryMetadata::default(),
        false,
    )]
    .into();
    tab.expanded_directories.insert(
        PathBuf::from("/work/inner"),
        ExpandedDirectory {
            entries: Vec::new().into(),
            listing_source: None,
            status: ExpandedDirectoryStatus::Loaded,
            load_generation: 0,
            load_cancel: None,
            directory_order_phase: DirectoryOrderPhase::Ready {
                field: NAME.field,
                direction: NAME.direction,
            },
        },
    );
    browser
}

fn folder(path: &str) -> RememberedPlace {
    RememberedPlace::Folder(PathBuf::from(path))
}

fn sort_largest_first(browser: &mut FileBrowser, place: RememberedPlace) {
    drop(browser.choose_folder_sort(place.clone(), SortChoice::Field(SortField::Size)));
    drop(browser.choose_folder_sort(place, SortChoice::Direction(SortDirection::Descending)));
}

fn sort_of(browser: &FileBrowser, directory: &str) -> ListSortPreference {
    ListSortPreference::of(&browser.listing_options(browser.active_pane_id(), Path::new(directory)))
}

/// 根层和 `/work/inner` 各重读过几次。
fn reloads(browser: &FileBrowser) -> (u64, u64) {
    let pane = browser.pane();
    let inner = &pane.tab().expanded_directories[Path::new("/work/inner")];
    (pane.directory_load_generation, inner.load_generation)
}

#[test]
fn a_folder_opened_inside_a_list_follows_the_list_and_a_column_sorts_itself() {
    let mut list = browser_in(BrowserViewMode::List);
    sort_largest_first(&mut list, folder("/work"));
    assert_eq!(sort_of(&list, "/work"), LARGEST_FIRST);
    assert_eq!(sort_of(&list, "/work/inner"), LARGEST_FIRST);

    let mut columns = browser_in(BrowserViewMode::Columns);
    sort_largest_first(&mut columns, folder("/work/inner"));
    assert_eq!(sort_of(&columns, "/work"), NAME);
    assert_eq!(sort_of(&columns, "/work/inner"), LARGEST_FIRST);
    assert_eq!(columns.default_display().sort, NAME);
}

#[test]
fn sorting_one_column_reads_only_that_column_again() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    drop(browser.choose_folder_sort(
        folder("/work/inner"),
        SortChoice::Field(SortField::Modified),
    ));
    assert_eq!(reloads(&browser), (0, 1));
}

#[test]
fn sorting_a_folder_leaves_the_other_side_of_the_split_alone() {
    let mut browser = browser_in(BrowserViewMode::List);
    drop(browser.open_directory_in_split(PathBuf::from("/elsewhere"), SplitAxis::Horizontal));
    let other = browser.active_pane_id();
    let generation = |browser: &FileBrowser, pane_id| {
        browser
            .pane_by_id(pane_id)
            .unwrap()
            .directory_load_generation
    };
    let before = generation(&browser, BrowserPaneId::PRIMARY);

    drop(browser.select_list_sort_column(other, ListColumnKind::Size));

    assert_eq!(generation(&browser, BrowserPaneId::PRIMARY), before);
    assert_eq!(
        browser.root_sort(&BrowserLocation::Directory(PathBuf::from("/elsewhere"))),
        ListSortPreference {
            field: SortField::Size,
            direction: SortDirection::Ascending,
        }
    );
    assert_eq!(
        browser.root_sort(&BrowserLocation::Directory(PathBuf::from("/work"))),
        NAME
    );
}

#[test]
fn changing_the_view_reads_a_folder_again_when_its_order_changes_with_it() {
    let mut browser = browser_in(BrowserViewMode::List);
    let pane = browser.active_pane_id();
    drop(browser.select_browser_view_mode(pane, BrowserViewMode::Icons));
    assert_eq!(reloads(&browser), (0, 0));
    drop(browser.select_browser_view_mode(pane, BrowserViewMode::List));

    sort_largest_first(&mut browser, folder("/work"));
    let (root, inner) = reloads(&browser);
    browser.tab_mut().selected = Some(PathBuf::from("/work/inner"));
    drop(browser.select_browser_view_mode(pane, BrowserViewMode::Columns));

    assert_eq!(sort_of(&browser, "/work/inner"), NAME);
    let after = reloads(&browser);
    assert_eq!(after.0, root);
    assert!(after.1 > inner);
}

#[test]
fn a_new_default_order_reaches_folders_without_their_own() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    let own = ListSortPreference {
        field: SortField::Kind,
        direction: SortDirection::Ascending,
    };
    drop(browser.choose_folder_sort(folder("/work/inner"), SortChoice::Field(own.field)));

    let default = FolderDisplay {
        sort: LARGEST_FIRST,
        ..browser.default_display()
    };
    drop(browser.update_folder_display(FolderDisplayMessage::DefaultChosen(default)));

    assert_eq!(sort_of(&browser, "/work"), LARGEST_FIRST);
    assert_eq!(sort_of(&browser, "/work/inner"), own);
    assert_eq!(
        browser.user_config.list_view_preferences.sort(),
        LARGEST_FIRST
    );
}

/// 展开的文件夹里有几项、多大和顺序无关：重排时留着，不然每换一次都要再数一遍。
#[test]
fn sorting_and_hiding_the_sorted_column_keep_the_counted_sizes() {
    let mut browser = browser_in(BrowserViewMode::List);
    let pane = browser.active_pane_id();
    let inner = PathBuf::from("/work/inner");
    let request = browser
        .list_directory_summary_cache
        .start_request(inner.clone(), true)
        .expect("还没数过");
    assert!(browser.list_directory_summary_cache.store_summary(
        &request,
        ListDirectorySummary {
            direct_child_count: 2,
            recursive_total_size: None,
        }
    ));

    drop(browser.select_list_sort_column(pane, ListColumnKind::Size));
    drop(browser.toggle_list_column_visibility(ListColumnKind::Size));

    assert!(browser
        .list_directory_summary_cache
        .summary_for_path(&inner)
        .is_some());
    assert_eq!(sort_of(&browser, "/work").field, SortField::Size);
}

fn sort_choices(rows: &[MenuRow]) -> Vec<(String, bool)> {
    let row = rows
        .iter()
        .find(|row| row.label == tr!("Sort By"))
        .expect("空白处的菜单里有排序方式");
    row.members()
        .iter()
        .map(|member| match &member.kind {
            MenuRowKind::Toggle { checked, .. } => (member.label.clone(), *checked),
            MenuRowKind::Action(_)
            | MenuRowKind::Submenu { .. }
            | MenuRowKind::TagDots(_)
            | MenuRowKind::Buttons { .. }
            | MenuRowKind::Note => {
                panic!("排序方式里都是能勾的")
            }
        })
        .collect()
}

#[test]
fn the_menu_in_a_column_shows_how_that_column_is_sorted() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    sort_largest_first(&mut browser, folder("/work/inner"));
    let checked = |browser: &FileBrowser, column: &str| {
        sort_choices(&browser.list_menu_rows(Some(Path::new(column))))
            .into_iter()
            .filter_map(|(label, checked)| checked.then_some(label))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        checked(&browser, "/work/inner"),
        [tr!("Size"), tr!("Descending")]
    );
    assert_eq!(
        checked(&browser, "/work"),
        [tr!("Name"), tr!("Ascending"), tr!("Use Default Sort")]
    );
}

#[test]
fn a_sort_chosen_in_another_window_shows_up_here() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    drop(
        browser.accept_stored_folder_displays(Ok(vec![StoredFolderDisplay {
            place: b"/work/inner".to_vec(),
            scope: DisplayScope::Own,
            view_mode: None,
            sort_field: Some("size".to_owned()),
            sort_direction: Some("descending".to_owned()),
            grouping: None,
        }])),
    );
    assert_eq!(sort_of(&browser, "/work/inner"), LARGEST_FIRST);
    assert_eq!(reloads(&browser), (0, 1));
}

fn go_to(browser: &mut FileBrowser, folder: &str) {
    drop(browser.navigate_to(PathBuf::from(folder), NavigationMode::RecordHistory));
}

fn turn_to(browser: &mut FileBrowser, view_mode: BrowserViewMode) {
    drop(browser.select_browser_view_mode(browser.active_pane_id(), view_mode));
}

fn grouping_in(browser: &FileBrowser, folder: &str) -> FileGroupingMode {
    browser.root_grouping(&BrowserLocation::Directory(PathBuf::from(folder)))
}

/// 从哪条路回来都一样：直接去、后退、上一级、新标签。
#[test]
fn a_folder_comes_back_in_the_view_chosen_for_it() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    go_to(&mut browser, "/work/pictures");
    turn_to(&mut browser, BrowserViewMode::Icons);
    go_to(&mut browser, "/work/pictures/trip");
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Columns);
    drop(browser.navigate_back());
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Icons);
    go_to(&mut browser, "/work/pictures/trip");
    drop(browser.navigate_up());
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Icons);
    assert_eq!(
        browser.tab().selected.as_deref(),
        Some(Path::new("/work/pictures/trip"))
    );
    go_to(&mut browser, "/work");
    drop(browser.open_directory_in_new_tab(PathBuf::from("/work/pictures")));
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Icons);
}

/// 上一级不是分栏看的，开着的栏接不过去：在那里选中出来的文件夹，不留一串看不见的栏。
#[test]
fn leaving_columns_for_a_parent_shown_otherwise_selects_the_folder_left() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    turn_to(&mut browser, BrowserViewMode::List);
    go_to(&mut browser, "/work/inner");
    let tab = browser.tab_mut();
    tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
    assert_eq!(tab.view_mode(), BrowserViewMode::Columns);
    go_to(&mut browser, "/work");
    let tab = browser.tab();
    assert_eq!(tab.view_mode(), BrowserViewMode::List);
    assert_eq!(tab.selected.as_deref(), Some(Path::new("/work/inner")));
    assert_eq!(tab.deepest_open_column_directory, None);
    assert!(tab.expanded_directories.is_empty());
}

/// 分栏里定位到别处的文件，从共同的上级一路展开；那个上级不是分栏看的就直接去文件所在的文件夹。
#[test]
fn a_file_found_past_a_folder_not_seen_in_columns_opens_its_own_folder() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    let found = PathBuf::from("/other/deep/found.txt");
    let icons = FolderDisplay {
        view_mode: BrowserViewMode::Icons,
        ..browser.default_display()
    };
    browser.remember_display(&folder("/"), icons);
    drop(browser.show_path_in_file_area(found.clone(), false));
    let tab = browser.tab();
    assert_eq!(tab.current_directory(), Some(Path::new("/other/deep")));
    assert_eq!(tab.view_mode(), BrowserViewMode::Columns);
    assert_eq!(tab.selected, Some(found));
}

#[test]
fn the_same_folder_on_both_sides_can_be_looked_at_two_ways() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    drop(browser.open_directory_in_split(PathBuf::from("/work"), SplitAxis::Horizontal));
    turn_to(&mut browser, BrowserViewMode::Icons);
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Icons);
    assert_eq!(
        browser.pane_tab(BrowserPaneId::PRIMARY).view_mode(),
        BrowserViewMode::Columns
    );
    go_to(&mut browser, "/elsewhere");
    go_to(&mut browser, "/work");
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Icons);
}

#[test]
fn a_new_default_view_turns_every_tab_that_follows_it() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    drop(browser.open_directory_in_new_tab(PathBuf::from("/own")));
    turn_to(&mut browser, BrowserViewMode::Gallery);
    drop(browser.open_directory_in_split(PathBuf::from("/beside"), SplitAxis::Horizontal));

    let default = FolderDisplay {
        view_mode: BrowserViewMode::List,
        ..browser.default_display()
    };
    drop(browser.update_folder_display(FolderDisplayMessage::DefaultChosen(default)));

    let views = browser.panes.iter().flat_map(|pane| &pane.tabs).map(|tab| {
        let folder = tab.current_directory().unwrap().to_path_buf();
        (folder, tab.view_mode())
    });
    let views: std::collections::HashMap<_, _> = views.collect();
    assert_eq!(views[Path::new("/work")], BrowserViewMode::List);
    assert_eq!(views[Path::new("/own")], BrowserViewMode::Gallery);
    assert_eq!(views[Path::new("/beside")], BrowserViewMode::List);
    assert_eq!(browser.user_config.browser_view_mode, BrowserViewMode::List);
}

#[test]
fn grouping_one_folder_leaves_the_others_and_reads_nothing_again() {
    let mut browser = browser_in(BrowserViewMode::List);
    let before = reloads(&browser);
    drop(
        browser.update_folder_display(FolderDisplayMessage::GroupingChosen(
            folder("/work"),
            FileGroupingMode::Kind,
        )),
    );
    assert_eq!(grouping_in(&browser, "/work"), FileGroupingMode::Kind);
    assert_eq!(grouping_in(&browser, "/other"), FileGroupingMode::None);
    // 分组只是怎么摆，不用再读一遍文件夹。
    assert_eq!(reloads(&browser), before);
}

fn display_choices(browser: &FileBrowser, column: &str) -> Vec<bool> {
    let rows = browser.list_menu_rows(Some(Path::new(column)));
    let row = rows.iter().find(|row| row.label == tr!("Display Style"));
    let checked = |member: &MenuRow| match &member.kind {
        MenuRowKind::Toggle { checked, .. } => *checked,
        MenuRowKind::Action(_)
        | MenuRowKind::Submenu { .. }
        | MenuRowKind::TagDots(_)
        | MenuRowKind::Buttons { .. }
        | MenuRowKind::Note => panic!("显示方式里都是能勾的"),
    };
    let members = row.expect("空白处的菜单里有显示方式").members();
    members.iter().map(checked).collect()
}

/// 分栏不分组，菜单里也没有。
#[test]
fn only_views_that_group_offer_grouping() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    let offers_grouping = |browser: &FileBrowser| {
        let rows = browser.list_menu_rows(Some(Path::new("/work")));
        rows.iter().any(|row| row.label == tr!("Group By"))
    };
    for view_mode in BrowserViewMode::ALL {
        turn_to(&mut browser, view_mode);
        let groups = view_mode != BrowserViewMode::Columns;
        assert_eq!(offers_grouping(&browser), groups, "{view_mode:?}");
    }
}

/// 空白处菜单的「视图」列着这里能用的几种，勾着正在用的；选一种就换过去。回收站没有分栏。
#[test]
fn the_menu_offers_every_view_usable_here_and_switches_to_it() {
    let offered = |rows: Vec<MenuRow>| {
        let view = rows.into_iter().find(|row| row.label == tr!("View"));
        let MenuRowKind::Submenu { members, .. } = view.expect("有「视图」").kind else {
            panic!("「视图」是子菜单");
        };
        members.into_iter().map(|row| match row.kind {
            MenuRowKind::Toggle { checked, message } => (row.label, checked, message),
            _ => panic!("每一项都能勾"),
        })
    };
    let mut browser = browser_in(BrowserViewMode::Columns);
    for (at, view_mode) in BrowserViewMode::ALL.into_iter().enumerate() {
        let rows = browser.list_menu_rows(Some(Path::new("/work")));
        let (_, _, chosen) = offered(rows).nth(at).expect("每种视图一项");
        drop(browser.update(chosen));
        assert_eq!(browser.tab().view_mode(), view_mode);
        let rows = browser.list_menu_rows(Some(Path::new("/work")));
        let checked: Vec<_> = offered(rows).map(|(_, checked, _)| checked).collect();
        assert_eq!(checked.iter().filter(|checked| **checked).count(), 1);
        assert!(checked[at], "{view_mode:?}");
    }
    drop(browser.open_trash_view(NavigationMode::RecordHistory));
    let labels: Vec<_> = offered(browser.display_menu_rows(&RememberedPlace::Trash))
        .map(|(label, _, _)| label)
        .collect();
    assert_eq!(labels.len(), BrowserViewMode::ALL.len() - 1);
    assert!(!labels.contains(&BrowserViewMode::Columns.label()));
}

/// 搜索结果里换视图只管这一次：不改文件夹记着的，也不改默认。
#[test]
fn a_view_chosen_among_search_results_stays_there() {
    let mut browser = browser_in(BrowserViewMode::List);
    let default = browser.default_display();
    let search = SearchWorkspaceState::new(
        PathBuf::from("/work"),
        PathBuf::from("/home"),
        None,
        SearchWorkspaceSessionId(1),
    );
    let results = BrowserLocation::Search(Box::new(search));
    drop(browser.enter_location(results, NavigationMode::RecordHistory));
    // 从列表看的文件夹里搜，结果也是列表。
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::List);
    turn_to(&mut browser, BrowserViewMode::Icons);
    go_to(&mut browser, "/elsewhere");
    assert_eq!(browser.tab().view_mode(), default.view_mode);
    assert_eq!(browser.default_display(), default);
}

/// 三样是勾着的状态：子文件夹也用这种、设为默认、用默认显示方式。
#[test]
fn what_is_seen_here_goes_to_subfolders_or_everywhere_and_can_be_taken_back() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    assert_eq!(display_choices(&browser, "/work"), [true, true, true]);
    turn_to(&mut browser, BrowserViewMode::Icons);
    assert_eq!(display_choices(&browser, "/work"), [false, false, false]);

    let given = FolderDisplayMessage::GivenToSubfolders(PathBuf::from("/work"));
    drop(browser.update_folder_display(given));
    assert_eq!(display_choices(&browser, "/work"), [true, false, false]);
    go_to(&mut browser, "/work/deep/below");
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Icons);
    go_to(&mut browser, "/elsewhere");
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Columns);

    go_to(&mut browser, "/work");
    let forgotten = FolderDisplayMessage::Forgotten(folder("/work"));
    drop(browser.update_folder_display(forgotten));
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Columns);
    assert_eq!(display_choices(&browser, "/work"), [true, true, true]);

    turn_to(&mut browser, BrowserViewMode::List);
    let made_default = FolderDisplayMessage::MadeDefault(folder("/work"));
    drop(browser.update_folder_display(made_default));
    assert_eq!(display_choices(&browser, "/work"), [true, true, true]);
    go_to(&mut browser, "/elsewhere");
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::List);
}

#[test]
fn the_trash_remembers_its_view_apart_from_folders() {
    let mut browser = browser_in(BrowserViewMode::Columns);
    drop(browser.open_trash_view(NavigationMode::RecordHistory));
    turn_to(&mut browser, BrowserViewMode::Icons);
    go_to(&mut browser, "/work");
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Columns);
    drop(browser.open_trash_view(NavigationMode::RecordHistory));
    assert_eq!(browser.tab().view_mode(), BrowserViewMode::Icons);
}
