use std::path::{Path, PathBuf};

use file_core::{EntryMetadata, SortDirection};

use super::*;
use crate::model::{BrowserLocation, ListDirectorySummary, RecursiveTotalSize};

fn file(name: &str, bytes: u64) -> DirectoryEntry {
    let metadata = EntryMetadata {
        len: bytes,
        filesystem_availability: DirectoryMetadataAvailability::Complete,
        ..EntryMetadata::default()
    };
    DirectoryEntry::new(
        Path::new("/files").join(name),
        FileKind::File,
        metadata,
        false,
    )
}

fn listing(
    entries: Vec<DirectoryEntry>,
    field: SortField,
    direction: SortDirection,
) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.options.sort_field = field;
    browser.options.sort_direction = direction;
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/files"));
    browser.tab_mut().entries = entries.into();
    browser
}

/// 按大小排时，不管从大到小还是从小到大，每一项说的都是占最大那个的几成；别的排法不说。
#[test]
fn shares_are_measured_against_the_largest_file_only_when_sorted_by_size() {
    let sorted = vec![file("small", 25), file("half", 50), file("large", 100)];
    let reversed: Vec<_> = sorted.iter().rev().cloned().collect();
    for (entries, direction) in [
        (sorted.clone(), SortDirection::Ascending),
        (reversed, SortDirection::Descending),
    ] {
        let browser = listing(entries, SortField::Size, direction);
        let largest = browser
            .largest_listed(browser.active_pane_id())
            .expect("有最大的");
        let shares = [0, 1, 2].map(|index| browser.share_of(largest, &sorted[index]));
        assert_eq!(shares, [0.25, 0.5, 1.0], "{direction:?}");
    }

    let by_name = listing(sorted, SortField::Name, SortDirection::Ascending);
    assert!(by_name.largest_listed(by_name.active_pane_id()).is_none());
    let empty = listing(
        vec![file("none", 0)],
        SortField::Size,
        SortDirection::Ascending,
    );
    assert!(empty.largest_listed(empty.active_pane_id()).is_none());
}

/// 文件夹按总大小写时也算进来，和文件用同一把尺子；写几项的文件夹不说，还没算出来的不挡着别的。
#[test]
fn folders_share_the_scale_only_when_their_total_size_is_written() {
    let folder = |name: &str| {
        let path = Path::new("/files").join(name);
        DirectoryEntry::new(path, FileKind::Directory, EntryMetadata::default(), false)
    };
    let (known, unknown, small) = (folder("known"), folder("unknown"), file("small", 50));
    let entries = vec![known.clone(), unknown.clone(), small.clone()];
    let mut browser = listing(entries, SortField::Size, SortDirection::Descending);
    let cache = &mut browser.list_directory_summary_cache;
    let request = cache.start_request(known.path().to_path_buf(), true);
    let summary = ListDirectorySummary {
        direct_child_count: 3,
        recursive_total_size: Some(RecursiveTotalSize {
            bytes: 200,
            complete: true,
        }),
    };
    assert!(cache.store_summary(&request.expect("还没算过"), summary));
    let pane = browser.active_pane_id();
    let largest = browser.largest_listed(pane).expect("文件有大小");
    assert_eq!(browser.share_of(largest, &small), 1.0, "写着几项时只看文件");

    browser.user_config.list_directory_size_display_mode =
        ListDirectorySizeDisplayMode::RecursiveTotalSize;
    let largest = browser.largest_listed(pane).expect("文件夹也有大小了");
    let shares = [&known, &unknown, &small].map(|entry| browser.share_of(largest, entry));
    assert_eq!(shares, [1.0, 0.0, 0.25]);
}
