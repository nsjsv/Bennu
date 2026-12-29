use std::collections::HashSet;
use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, EntryMetadata, FileKind, ScanOptions};

use super::*;
use crate::app::listing_order::ListingOrder;

fn listing(names: &[&str]) -> DirectoryEntrySnapshot {
    names
        .iter()
        .map(|name| {
            DirectoryEntry::new(
                Path::new("/d").join(name),
                FileKind::File,
                EntryMetadata::default(),
                false,
            )
        })
        .collect::<Vec<_>>()
        .into()
}

fn paths(selected: &SelectedPaths) -> HashSet<PathBuf> {
    selected.to_path_set()
}

#[test]
fn every_change_gets_a_new_revision_and_reading_does_not() {
    let mut selected = SelectedPaths::default();
    let before = selected.revision();
    selected.insert(PathBuf::from("/a"));
    let after_insert = selected.revision();
    assert_ne!(after_insert, before);
    assert!(selected.contains(Path::new("/a")));
    assert_eq!(selected.revision(), after_insert);
    selected.replace(HashSet::new());
    assert_ne!(selected.revision(), after_insert);
}

/// 跟着选中走的统计、菜单都按版本号判断要不要重算。
#[test]
fn choosing_what_is_already_chosen_changes_nothing() {
    let entries = listing(&["a", "b", "c", "d"]);
    let mut selected = SelectedPaths::default();
    selected.replace_with(&[(entries.clone(), vec![0..2, 3..4])]);
    let before = (selected.revision(), selected.mark());

    selected.replace_with(&[(entries.clone(), vec![3..4, 0..2])]);
    assert_eq!((selected.revision(), selected.mark()), before);

    selected.replace_with(&[(entries.clone(), vec![0..2])]);
    assert_ne!(selected.revision(), before.0);
    assert!(selected.changes_since(before.1).is_none());
    assert_eq!(selected.ranges_in(&entries), vec![0..2]);
}

#[test]
fn item_changes_are_recorded_and_wholesale_changes_open_a_new_ledger() {
    let mut selected = SelectedPaths::from(HashSet::from([PathBuf::from("/a")]));
    let mark = selected.mark();
    selected.insert(PathBuf::from("/b"));
    selected.insert(PathBuf::from("/b"));
    selected.remove(Path::new("/a"));
    selected.remove(Path::new("/missing"));
    let changes = selected.changes_since(mark).unwrap();
    assert!(matches!(&changes[0], SelectionChange::Added(path) if path == Path::new("/b")));
    assert!(matches!(&changes[1], SelectionChange::Removed(path) if path == Path::new("/a")));
    assert_eq!(changes.len(), 2);
    assert!(selected.changes_since(selected.mark()).unwrap().is_empty());

    selected.clear();
    assert!(selected.changes_since(mark).is_none());
    let cleared = selected.mark();
    selected.retain(|_| true);
    assert!(selected.changes_since(cleared).unwrap().is_empty());
}

#[test]
fn a_ledger_longer_than_the_selection_starts_over() {
    let mut selected = SelectedPaths::default();
    let mark = selected.mark();
    for _ in 0..100 {
        selected.insert(PathBuf::from("/a"));
        selected.remove(Path::new("/a"));
    }
    assert!(selected.changes_since(mark).is_none());
    assert!(selected.changes_since(selected.mark()).is_some());
}

#[test]
fn a_cloned_selection_has_its_own_ledger_and_shares_nothing_mutable() {
    let entries = listing(&["a", "b"]);
    let mut selected = SelectedPaths::default();
    selected.select_indices(&entries, 0..2);
    let mut clone = selected.clone();
    assert!(clone.changes_since(selected.mark()).is_none());
    clone.remove(Path::new("/d/a"));
    assert!(selected.contains(Path::new("/d/a")));
    assert!(!clone.contains(Path::new("/d/a")));
}

/// 按下标选的和按路径选的是同一回事：问、数、遍历、去掉都一样。
#[test]
fn index_selection_behaves_like_path_selection() {
    let entries = listing(&["a", "b", "c", "d"]);
    let mut selected = SelectedPaths::default();
    selected.insert(PathBuf::from("/d/b"));
    selected.insert(PathBuf::from("/elsewhere/x"));
    let mark = selected.mark();
    selected.select_indices(&entries, 0..3);
    assert_eq!(selected.len(), 4);
    assert_eq!(
        paths(&selected),
        HashSet::from(["/d/a", "/d/b", "/d/c", "/elsewhere/x"].map(PathBuf::from))
    );
    // b 原来按路径选着：挪进位图，不重复记，也不算新加的。
    let added: Vec<u32> = selected
        .changes_since(mark)
        .unwrap()
        .iter()
        .flat_map(|change| match change {
            SelectionChange::AddedIndices { indices, .. } => indices.clone(),
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(added, [0, 2]);

    assert!(selected.contains_entry(&entries, 1));
    assert!(!selected.contains_entry(&entries, 3));
    assert!(selected.remove(Path::new("/d/b")));
    assert!(!selected.contains(Path::new("/d/b")));
    assert!(selected.remove(Path::new("/d/a")));
    assert_eq!(
        paths(&selected),
        HashSet::from(["/d/c", "/elsewhere/x"].map(PathBuf::from))
    );
    assert_eq!(selected.len(), 2);

    // 目录有变化，旧快照还在回答：按路径问答案不变。
    let newer = listing(&["c", "e"]);
    assert!(selected.contains(newer[0].path()));
    assert!(selected.contains_entry(&newer, 0));
    assert!(!selected.contains_entry(&newer, 1));

    selected.retain(|path| path.starts_with("/d"));
    assert_eq!(paths(&selected), HashSet::from([PathBuf::from("/d/c")]));
    assert_eq!(selected.len(), 1);
}

#[test]
fn selecting_a_whole_listing_needs_no_paths() {
    let names: Vec<String> = (0..1000).map(|index| format!("f{index}")).collect();
    let entries = listing(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let mut selected = SelectedPaths::default();
    selected.select_indices(&entries, 0..entries.len());
    assert_eq!(selected.len(), 1000);
    assert!(selected.contains(Path::new("/d/f999")));
    assert_eq!(selected.items().count(), 1000);
    assert!(selected
        .items()
        .all(|item| matches!(item, SelectedItem::Entry(_))));
}

fn file(name: &str) -> DirectoryEntry {
    DirectoryEntry::new(
        Path::new("/d").join(name),
        FileKind::File,
        EntryMetadata::default(),
        false,
    )
}

fn set(names: &[&str]) -> HashSet<PathBuf> {
    names
        .iter()
        .map(|name| Path::new("/d").join(name))
        .collect()
}

/// 列表编辑后选中跟到新快照：位置挪了的照样选着，内容变了（同路径换了条目）的仍选着，删掉的不再选，
/// 新加的不选；选中的位图指着新快照（旧快照不再被留着）。
#[test]
fn selection_follows_a_listing_edit() {
    let order = ListingOrder::as_scanned(&ScanOptions::default());
    let mut entries = listing(&["b", "c", "d", "e"]).in_directory(Path::new("/d"));
    let mut selected = SelectedPaths::default();
    selected.select_indices(&entries, 0..4);
    let edit = entries
        .apply_edit([Path::new("/d/c")], vec![file("a"), file("d")], &order)
        .unwrap();

    selected.follow_edit(&entries, &edit);

    assert_eq!(paths(&selected), set(&["b", "d", "e"]));
    assert_eq!(selected.len(), 3);
    assert!(selected
        .listing_indices()
        .all(|(listed, _)| listed.revision() == entries.revision()));
}

/// 拿掉一棵子树只碰它自己和它下面的：目录在它下面的位图整个丢掉，它是列表的直接子项时清那一位，
/// 按路径记的那一段删掉，别的不动。
#[test]
fn forgetting_a_subtree_drops_only_what_is_under_it() {
    let root = listing(&["a", "sub", "z"]).in_directory(Path::new("/d"));
    let below = ["x", "y"]
        .iter()
        .map(|name| {
            DirectoryEntry::new(
                Path::new("/d/sub").join(name),
                FileKind::File,
                EntryMetadata::default(),
                false,
            )
        })
        .collect::<DirectoryEntrySnapshot>()
        .in_directory(Path::new("/d/sub"));
    let mut selected = SelectedPaths::default();
    selected.select_indices(&root, 0..3);
    selected.select_indices(&below, 0..2);
    selected.insert(PathBuf::from("/d/sub/deep/file"));
    selected.insert(PathBuf::from("/d/sub-other"));

    selected.forget_subtree(Path::new("/d/sub"));

    assert_eq!(
        paths(&selected),
        HashSet::from([
            PathBuf::from("/d/a"),
            PathBuf::from("/d/z"),
            PathBuf::from("/d/sub-other"),
        ])
    );
    assert_eq!(selected.len(), 3);
}

/// 改名、移动后选中跟着换路径；一批里 a→b、b→c 时原来的 a 到 b、原来的 b 到 c，不会串。
#[test]
fn selection_migrates_with_completed_moves() {
    let entries = listing(&["a", "b", "keep"]).in_directory(Path::new("/d"));
    let mut selected = SelectedPaths::default();
    selected.select_indices(&entries, 0..3);
    selected.insert(PathBuf::from("/d/folder/inner"));
    let migrations = CompletedPathMigrations::from(vec![
        file_operations::CompletedPathMigration::new(PathBuf::from("/d/a"), PathBuf::from("/d/b")),
        file_operations::CompletedPathMigration::new(PathBuf::from("/d/b"), PathBuf::from("/d/c")),
        file_operations::CompletedPathMigration::new(
            PathBuf::from("/d/folder"),
            PathBuf::from("/e/folder"),
        ),
    ]);

    selected.migrate(&migrations);

    assert_eq!(
        paths(&selected),
        HashSet::from([
            PathBuf::from("/d/b"),
            PathBuf::from("/d/c"),
            PathBuf::from("/d/keep"),
            PathBuf::from("/e/folder/inner"),
        ])
    );
    assert_eq!(selected.len(), 4);
}

/// 整字搬位和逐位搬结果一样：随机的位图、随机的起点和长度（跨字、不对齐、整 64 位都有）。
#[test]
fn copying_bit_ranges_matches_copying_bit_by_bit() {
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut random = |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound as u64) as usize
    };
    for _ in 0..2000 {
        let source = (0..6)
            .map(|_| random(usize::MAX) as u64)
            .collect::<Vec<_>>();
        let from = random(300);
        let len = random(384 - from);
        let to = random(384 - len + 1);
        let mut target = vec![0; 6];
        copy_bits(&source, from, &mut target, to, len);
        let bit = |words: &[u64], at: usize| words[at / 64] >> (at % 64) & 1 == 1;
        for at in 0..384 {
            let expected = at >= to && at < to + len && bit(&source, from + at - to);
            assert_eq!(
                bit(&target, at),
                expected,
                "from {from} len {len} to {to} at {at}"
            );
        }
    }
}

/// 目录整个重读：指着原来那份的选中按对应关系换到新列表，没了的去掉；读的过程中显示的半截列表上
/// 选的、按路径记的也逐个换过去。
#[test]
fn selection_follows_a_reloaded_listing() {
    let old = listing(&["a", "b", "c"]).in_directory(Path::new("/d"));
    let partial = listing(&["c"]).in_directory(Path::new("/d"));
    let new = listing(&["a", "c", "z"]).in_directory(Path::new("/d"));
    let mut selected = SelectedPaths::default();
    selected.select_indices(&old, 0..2);
    selected.select_indices(&partial, [0]);
    selected.insert(PathBuf::from("/d/z"));
    selected.insert(PathBuf::from("/elsewhere/kept"));

    selected.follow_replacement(Path::new("/d"), &new, Some(&new.replacing(&old)));

    assert_eq!(
        paths(&selected),
        HashSet::from([
            PathBuf::from("/d/a"),
            PathBuf::from("/d/c"),
            PathBuf::from("/d/z"),
            PathBuf::from("/elsewhere/kept"),
        ])
    );
    assert_eq!(selected.len(), 4);
    assert!(selected
        .listing_indices()
        .all(|(listed, _)| listed.revision() == new.revision()));
}

/// 整表重排后选中按新旧位置换到新快照，选的还是那些。
#[test]
fn selection_follows_a_reorder() {
    let old = listing(&["a", "b", "c", "d"]);
    let new = listing(&["d", "c", "b", "a"]);
    let mut selected = SelectedPaths::default();
    selected.select_indices(&old, [0, 2]);

    selected.follow_reorder(old.revision(), &new, &[3, 2, 1, 0]);

    assert_eq!(paths(&selected), set(&["a", "c"]));
    let indices = selected
        .listing_indices()
        .flat_map(|(listed, indices)| {
            assert_eq!(listed.revision(), new.revision());
            indices.collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(indices, [1, 3]);
}

/// 列表要的「选中的几段」：整段选的跨字、满字都对，别的快照里选的、按路径记的也在。
#[test]
fn ranges_in_a_listing_cover_runs_across_words_and_paths_kept_elsewhere() {
    let names: Vec<String> = (0..200).map(|index| format!("{index:03}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let entries = listing(&names);
    let older = listing(&names[..10]);
    let mut selected = SelectedPaths::default();
    selected.select_indices(&entries, (3..140).chain([150, 199]));
    selected.select_indices(&older, [5]);
    selected.insert(PathBuf::from("/d/170"));
    selected.insert(PathBuf::from("/elsewhere"));

    let mut covered: Vec<usize> = selected.ranges_in(&entries).into_iter().flatten().collect();
    covered.sort_unstable();
    covered.dedup();

    let expected: Vec<usize> = (3..140).chain([150, 170, 199]).collect();
    assert_eq!(covered, expected);
}

/// 选得少不留着整份列表，一大片的不逐个抄；就地展开的文件夹里的都不带走。
#[test]
fn what_is_put_away_is_only_what_was_in_the_folder_itself() {
    let folder = Path::new("/d");
    let in_folder = |folder: &str, count: usize| -> DirectoryEntrySnapshot {
        let paths = (0..count).map(|index| PathBuf::from(format!("{folder}/{index}")));
        let entries = paths
            .map(|path| DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false));
        let entries: DirectoryEntrySnapshot = entries.collect();
        entries.in_directory(Path::new(folder))
    };
    for (count, keeps_the_listing) in [(3, false), (3_000, true)] {
        let entries = in_folder("/d", count);
        let mut selected = SelectedPaths::default();
        selected.select_indices(&entries, 0..count);
        selected.select_indices(&in_folder("/d/open", 5), 0..5);

        let away = selected.put_away(folder);

        assert!(selected.is_empty());
        assert_eq!(away.len(), count);
        assert!(away.iter().all(|path| path.parent() == Some(folder)));
        assert_eq!(away.listing_of(folder).is_some(), keeps_the_listing);
        // 头一批才列出来几个：从少的那边找，找到的一样。
        let first = in_folder("/d", 2);
        let mut found = away.ranges_in(&first);
        found.sort_by_key(|range| range.start);
        assert_eq!(found.into_iter().flatten().collect::<Vec<_>>(), [0, 1]);
    }
}
