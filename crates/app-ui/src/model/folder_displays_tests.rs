use file_operations::CompletedPathMigration;

use super::*;

const NAMES: ListSortPreference = ListSortPreference {
    field: SortField::Name,
    direction: SortDirection::Ascending,
};
const NEWEST: ListSortPreference = ListSortPreference {
    field: SortField::Modified,
    direction: SortDirection::Descending,
};
const DEFAULT: FolderDisplay = FolderDisplay {
    view_mode: BrowserViewMode::Columns,
    sort: NAMES,
    grouping: FileGroupingMode::None,
};
const PICTURES: FolderDisplay = FolderDisplay {
    view_mode: BrowserViewMode::Icons,
    sort: NEWEST,
    grouping: FileGroupingMode::Kind,
};

fn folder(path: &str) -> RememberedPlace {
    RememberedPlace::Folder(PathBuf::from(path))
}

fn downloads() -> RememberedPlace {
    folder("/home/user/Downloads")
}

fn sort_newest_first(displays: &mut FolderDisplays, place: &RememberedPlace) {
    displays.choose_sort(place, SortChoice::Field(NEWEST.field), DEFAULT);
    displays.choose_sort(place, SortChoice::Direction(NEWEST.direction), DEFAULT);
}

/// 存下的那一批读回来是什么样；这一批里不该有忘掉的。
fn read_back(displays: &mut FolderDisplays) -> Vec<StoredFolderDisplay> {
    let changes = displays.start_saving().expect("有改动要存");
    changes
        .into_iter()
        .map(|change| match change {
            FolderDisplayChange::Remember(row) => row,
            FolderDisplayChange::Forget { place, .. } => panic!("{place:?} 没有恢复默认"),
        })
        .collect()
}

#[test]
fn a_folder_shown_like_the_default_follows_the_default_again() {
    let mut displays = FolderDisplays::default();
    displays.remember(&downloads(), PICTURES, DEFAULT);
    assert_eq!(displays.display_of(&downloads(), DEFAULT), PICTURES);
    assert_eq!(displays.display_of(&folder("/home/user"), DEFAULT), DEFAULT);

    displays.remember(&downloads(), DEFAULT, DEFAULT);
    assert!(displays.follows_default(&downloads()));
    assert_eq!(displays.display_of(&downloads(), PICTURES), PICTURES);
}

/// 只改了一样，别的几样还跟着默认走。
#[test]
fn only_what_was_changed_stops_following_the_default() {
    let mut displays = FolderDisplays::default();
    sort_newest_first(&mut displays, &downloads());
    let new_default = FolderDisplay {
        sort: NAMES,
        ..PICTURES
    };
    let expected = FolderDisplay {
        sort: NEWEST,
        ..PICTURES
    };
    assert_eq!(displays.display_of(&downloads(), new_default), expected);
}

#[test]
fn every_header_click_changes_the_order_whatever_the_default_is() {
    for sort in [NAMES, NEWEST] {
        let default = FolderDisplay { sort, ..DEFAULT };
        for field in [SortField::Name, SortField::Modified, SortField::Size] {
            let mut displays = FolderDisplays::default();
            for _ in 0..5 {
                let before = displays.sort_of(&downloads(), sort);
                displays.choose_sort(&downloads(), SortChoice::HeaderClick(field), default);
                assert_ne!(displays.sort_of(&downloads(), sort), before);
            }
        }
    }
    let default = FolderDisplay {
        sort: NEWEST,
        ..DEFAULT
    };
    let mut displays = FolderDisplays::default();
    let after_clicks = [(); 3].map(|()| {
        let click = SortChoice::HeaderClick(SortField::Size);
        displays.choose_sort(&downloads(), click, default);
        displays.sort_of(&downloads(), NEWEST)
    });
    let by_size = |direction| ListSortPreference {
        field: SortField::Size,
        direction,
    };
    assert_eq!(
        after_clicks,
        [
            by_size(SortDirection::Ascending),
            by_size(SortDirection::Descending),
            NEWEST
        ]
    );
}

#[test]
fn what_is_given_to_subfolders_replaces_theirs_and_leaves_the_rest_alone() {
    let mut displays = FolderDisplays::default();
    let (pictures, trip) = (folder("/pictures"), folder("/pictures/2026/trip"));
    let beside = folder("/pictures-old");
    for own in [&trip, &beside] {
        sort_newest_first(&mut displays, own);
    }
    let shown = FolderDisplay {
        sort: NAMES,
        ..PICTURES
    };
    let folder_of = |place: &RememberedPlace| place.folder().unwrap().to_path_buf();
    assert!(!displays.subfolders_look_like(&folder_of(&pictures), DEFAULT, DEFAULT));
    displays.remember_for_subfolders(&folder_of(&pictures), shown, DEFAULT);

    assert!(displays.subfolders_look_like(&folder_of(&pictures), shown, DEFAULT));
    assert_eq!(displays.display_of(&trip, DEFAULT), shown);
    assert_eq!(displays.display_of(&pictures, DEFAULT), DEFAULT);
    assert_eq!(displays.display_of(&beside, DEFAULT).sort, NEWEST);

    // 子文件夹之后自己改的听它自己的；离得最近的上级说了算。
    sort_newest_first(&mut displays, &trip);
    assert_eq!(displays.display_of(&trip, DEFAULT), PICTURES);
    displays.remember_for_subfolders(Path::new("/pictures/2026"), DEFAULT, DEFAULT);
    assert_eq!(displays.display_of(&trip, DEFAULT), DEFAULT);
    assert_eq!(
        displays.display_of(&folder("/pictures/2025"), DEFAULT),
        shown
    );

    displays.forget(&pictures);
    assert_eq!(
        displays.display_of(&folder("/pictures/2025"), DEFAULT),
        DEFAULT
    );
}

#[test]
fn what_is_remembered_goes_along_when_folders_are_renamed_or_swapped() {
    let mut displays = FolderDisplays::default();
    let (left, right) = (folder("/work/left"), folder("/work/right"));
    sort_newest_first(&mut displays, &left);
    displays.remember(&folder("/work/right/inner"), PICTURES, DEFAULT);
    displays.remember_for_subfolders(Path::new("/work/left"), PICTURES, DEFAULT);
    let moves = [("/work/left", "/work/right"), ("/work/right", "/work/left")];
    let swapped =
        moves.map(|(from, to)| CompletedPathMigration::new(PathBuf::from(from), PathBuf::from(to)));
    displays.follow(&swapped.to_vec().into());

    assert_eq!(displays.display_of(&right, DEFAULT).sort, NEWEST);
    assert!(displays.follows_default(&left));
    assert_eq!(
        displays.display_of(&folder("/work/left/inner"), DEFAULT),
        PICTURES
    );
    assert_eq!(
        displays.display_of(&folder("/work/right/new"), DEFAULT),
        PICTURES
    );
}

#[test]
fn what_is_saved_reads_back_as_the_same_places() {
    let odd = RememberedPlace::Folder(PathBuf::from(OsString::from_vec(b"/x/\xff".to_vec())));
    let places = [downloads(), odd, RememberedPlace::Trash];
    let mut displays = FolderDisplays::default();
    for place in &places {
        displays.remember(place, PICTURES, DEFAULT);
    }
    displays.remember_for_subfolders(Path::new("/music"), PICTURES, DEFAULT);

    let read = FolderDisplays::from_stored(read_back(&mut displays));
    for place in &places {
        assert_eq!(read.display_of(place, DEFAULT), PICTURES);
    }
    assert_eq!(read.display_of(&folder("/music/album"), DEFAULT), PICTURES);
    assert_eq!(read.display_of(&folder("/music"), DEFAULT), DEFAULT);
}

#[test]
fn a_change_made_while_saving_waits_for_the_next_save_and_is_not_overwritten() {
    let mut displays = FolderDisplays::default();
    sort_newest_first(&mut displays, &downloads());
    let stored = read_back(&mut displays);
    displays.forget(&downloads());
    assert_eq!(displays.start_saving(), None);
    // 这时读到的是第一批写下的：换上就把刚选的冲掉了。
    displays.adopt(stored.clone());
    assert!(displays.follows_default(&downloads()));

    displays.finish_saving();
    assert_eq!(
        displays.start_saving(),
        Some(vec![FolderDisplayChange::Forget {
            place: downloads().stored(),
            scope: DisplayScope::Own,
        }])
    );
    displays.finish_saving();
    displays.adopt(stored);
    assert_eq!(displays.sort_of(&downloads(), NAMES), NEWEST);
}
