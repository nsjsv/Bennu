use std::path::{Path, PathBuf};

use bennu_state::StoredFolderSort;
use file_core::{DirectoryEntry, EntryMetadata, FileKind, SortDirection, SortField};

use super::FileBrowser;
use crate::config;
use crate::context_menu_rows::{MenuRow, MenuRowKind};
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserViewMode, DirectoryCollectionPhase, DirectoryOrderPhase,
    ExpandedDirectory, ExpandedDirectoryStatus, ListColumnKind, ListDirectorySummary,
    ListSortPreference, SortChoice, SortedPlace, SplitAxis,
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

fn folder(path: &str) -> SortedPlace {
    SortedPlace::Folder(PathBuf::from(path))
}

fn sort_largest_first(browser: &mut FileBrowser, place: SortedPlace) {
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
    assert_eq!(columns.default_sort(), NAME);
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

    drop(browser.select_default_sort(LARGEST_FIRST));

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
        browser.accept_stored_folder_sorts(Ok(vec![StoredFolderSort {
            place: b"/work/inner".to_vec(),
            field: "size".to_owned(),
            direction: "descending".to_owned(),
        }])),
    );
    assert_eq!(sort_of(&browser, "/work/inner"), LARGEST_FIRST);
    assert_eq!(reloads(&browser), (0, 1));
}
