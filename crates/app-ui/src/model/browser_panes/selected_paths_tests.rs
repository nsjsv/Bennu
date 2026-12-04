use std::collections::HashSet;
use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use super::*;

fn listing(names: &[&str]) -> DirectoryEntrySnapshot {
    names
        .iter()
        .map(|name| {
            DirectoryEntry::new(
                Path::new("/d").join(name),
                FileKind::File,
                EntryMetadata::default(),
                false,
                false,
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
    selected.deselect_indices(&entries, [0, 3]);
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
