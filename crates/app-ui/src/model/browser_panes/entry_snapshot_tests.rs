use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;

use file_core::{EntryMetadata, FileKind, SortField};

use super::*;

fn entry(path: &str) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(path),
        FileKind::File,
        EntryMetadata::default(),
        false,
    )
}

fn names(snapshot: &DirectoryEntrySnapshot, paths: &[&str]) -> Vec<Option<String>> {
    paths
        .iter()
        .map(|path| {
            snapshot
                .find(Path::new(path))
                .map(|entry| entry.path().display().to_string())
        })
        .collect()
}

#[test]
fn entries_are_found_by_path() {
    let snapshot: DirectoryEntrySnapshot = (0..1000)
        .map(|index| entry(&format!("/dir/file-{index}")))
        .collect();

    assert_eq!(
        names(
            &snapshot,
            &["/dir/file-0", "/dir/file-999", "/dir/file-1000"]
        ),
        [
            Some("/dir/file-0".to_owned()),
            Some("/dir/file-999".to_owned()),
            None
        ]
    );
}

/// 改了条目（这里是原地改名、删一项）之后按新内容找，索引不会留着旧位置。
#[test]
fn changing_entries_drops_the_index() {
    let mut snapshot =
        DirectoryEntrySnapshot::from(vec![entry("/dir/a"), entry("/dir/b"), entry("/dir/c")]);
    assert!(snapshot.find(Path::new("/dir/b")).is_some());

    snapshot.make_mut()[1].relocate(PathBuf::from("/dir/renamed"));
    snapshot.make_mut().remove(0);

    assert_eq!(
        names(&snapshot, &["/dir/b", "/dir/renamed", "/dir/c", "/dir/a"]),
        [
            None,
            Some("/dir/renamed".to_owned()),
            Some("/dir/c".to_owned()),
            None
        ]
    );
}

/// 克隆共用条目；改其中一份先复制，另一份照旧能按原来的内容找到。
#[test]
fn clones_share_entries_until_one_changes() {
    let original = DirectoryEntrySnapshot::from(vec![entry("/dir/a"), entry("/dir/b")]);
    assert!(original.find(Path::new("/dir/a")).is_some());
    let mut changed = original.clone();
    assert!(changed.shares_entries_with(&original));

    changed
        .make_mut()
        .retain(|entry| entry.path() != Path::new("/dir/a"));

    assert!(!changed.shares_entries_with(&original));
    assert!(changed.find(Path::new("/dir/a")).is_none());
    assert!(original.find(Path::new("/dir/a")).is_some());
}

/// 版本号认内容：克隆沿用，任何一次改动（哪怕独占、原地改）都换新号，两份不同的快照号不同。
#[test]
fn revision_changes_with_content_only() {
    let mut snapshot = DirectoryEntrySnapshot::from(vec![entry("/dir/a")]);
    let other = DirectoryEntrySnapshot::from(vec![entry("/dir/a")]);
    let clone = snapshot.clone();
    assert_eq!(clone.revision(), snapshot.revision());
    assert_ne!(other.revision(), snapshot.revision());

    drop(clone);
    let before = snapshot.revision();
    snapshot.make_mut()[0].relocate(PathBuf::from("/dir/b"));
    assert_ne!(snapshot.revision(), before);
}

fn sized(path: &str, kind: FileKind, len: u64) -> DirectoryEntry {
    DirectoryEntry::new(
        PathBuf::from(path),
        kind,
        EntryMetadata {
            len,
            ..EntryMetadata::default()
        },
        false,
    )
}

/// 随机一串增删改一批批合进来，每一批之后都和把剩下的条目整份重排一模一样：顺序、按路径找到的位置、
/// 编辑给的旧位置 → 新位置。名字里大小写、数字混着（自然序），也有文件夹（排在前面）。
#[test]
fn batched_edits_match_a_full_sort() {
    let options = file_core::ScanOptions::default();
    let order = ListingOrder::as_scanned(&options);
    let compare = |left: &DirectoryEntry, right: &DirectoryEntry| {
        file_core::compare_entries(left, right, &options)
    };
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound as u64) as usize
    };
    let name = |index: usize| {
        let stem = ["a", "B", "file", "File", "img"][index % 5];
        format!("/dir/{stem}{}", index / 5)
    };
    let kind = |index: usize| {
        if index % 7 == 0 {
            FileKind::Directory
        } else {
            FileKind::File
        }
    };
    let mut generation = 0;
    for _ in 0..200 {
        let mut model: HashMap<usize, DirectoryEntry> = HashMap::new();
        for index in 0..60 {
            if random(2) == 0 {
                model.insert(index, sized(&name(index), kind(index), 0));
            }
        }
        let mut sorted = model.values().cloned().collect::<Vec<_>>();
        sorted.sort_by(compare);
        let mut snapshot = DirectoryEntrySnapshot::from(sorted);
        snapshot.build_path_index();
        for _ in 0..6 {
            generation += 1;
            let mut changes = HashMap::new();
            for _ in 0..1 + random(5) {
                let index = random(60);
                let path = PathBuf::from(name(index));
                if random(3) == 0 {
                    changes.insert(path, None);
                } else {
                    changes.insert(path, Some(sized(&name(index), kind(index), generation)));
                }
            }
            let before = snapshot.iter().cloned().collect::<Vec<_>>();
            for (path, change) in &changes {
                let index = (0..60)
                    .find(|index| Path::new(&name(*index)) == path)
                    .unwrap();
                match change {
                    Some(entry) => model.insert(index, entry.clone()),
                    None => model.remove(&index),
                };
            }
            let mut expected = model.values().cloned().collect::<Vec<_>>();
            expected.sort_by(compare);

            let gone = changes.iter().filter(|(_, change)| change.is_none());
            let arrived = changes.values().flatten().cloned().collect();
            let edit = snapshot.apply_edit(gone.map(|(path, _)| path.as_path()), arrived, &order);

            let shown = |entries: &[DirectoryEntry]| {
                entries
                    .iter()
                    .map(|entry| (entry.path().to_path_buf(), entry.size()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(shown(&snapshot), shown(&expected));
            for (position, entry) in snapshot.iter().enumerate() {
                assert_eq!(snapshot.position(entry.path()), Some(position));
            }
            let Some(edit) = edit else {
                assert_eq!(shown(&before), shown(&snapshot));
                continue;
            };
            for (old_position, entry) in before.iter().enumerate() {
                let expected_position = (!changes.contains_key(entry.path()))
                    .then(|| snapshot.position(entry.path()))
                    .flatten();
                assert_eq!(edit.new_position(old_position), expected_position);
            }
        }
    }
}

/// 排序的依据变了、要换位置的那一项（文件夹的大小算出来了）还站在原来的地方，和左右已经不是排好的：往哪边挪、
/// 挪多远都落在该在的位置。
#[test]
fn an_entry_that_moves_ignores_where_it_stood() {
    let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let order = ListingOrder::as_scanned(&ScanOptions {
        sort_field: SortField::Size,
        ..ScanOptions::default()
    });
    for moved in names {
        for weight in (0..20).step_by(2) {
            let weighed = |(index, name): (usize, &&str)| {
                let weight = match *name == moved {
                    true => weight,
                    false => index as u64 * 2 + 1,
                };
                sized(&format!("/dir/{name}"), FileKind::File, weight)
            };
            let mut snapshot: DirectoryEntrySnapshot =
                names.iter().enumerate().map(weighed).collect();

            let arrived = snapshot.find(Path::new(&format!("/dir/{moved}"))).cloned();
            snapshot
                .apply_edit([], arrived.into_iter().collect(), &order)
                .unwrap();

            assert!(
                snapshot.is_sorted_by_key(DirectoryEntry::size),
                "{moved} → {weight}: {snapshot:?}"
            );
        }
    }
}

/// 找到第几个为止，比较的次数只跟它离得多远的对数有关：几万个连着的不逐个比。
#[test]
fn a_run_is_measured_without_looking_at_every_item() {
    for length in [0, 1, 2, 3, 700, 65_535, 65_536, 99_999, 100_000] {
        let looked_at = Cell::new(0);
        let found = run_end(0..100_000, |item| {
            looked_at.set(looked_at.get() + 1);
            item < length
        });
        assert_eq!(found, length);
        assert!(looked_at.get() <= 36, "{length}: {}", looked_at.get());
    }
}

/// 整个目录重读后新旧列表的对应：同一路径的条目新旧位置对得上，没了的在 `removed`、新来的在
/// `inserted`，其余的位置一律对不上（`None`）。
#[test]
fn replacing_maps_every_path_kept_across_a_reload() {
    let old = DirectoryEntrySnapshot::from(
        ["a", "b", "c", "d", "e"]
            .iter()
            .map(|name| entry(&format!("/dir/{name}")))
            .collect::<Vec<_>>(),
    );
    let new = DirectoryEntrySnapshot::from(
        ["0", "a", "c", "d", "x", "e"]
            .iter()
            .map(|name| entry(&format!("/dir/{name}")))
            .collect::<Vec<_>>(),
    );

    let edit = new.replacing(&old);

    let mapped = (0..old.len())
        .map(|position| edit.new_position(position))
        .collect::<Vec<_>>();
    assert_eq!(mapped, [Some(1), None, Some(2), Some(3), Some(5)]);
    let paths = |entries: &[DirectoryEntry]| {
        entries
            .iter()
            .map(|entry| entry.path().display().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(paths(&edit.removed), ["/dir/b"]);
    assert_eq!(paths(&edit.inserted), ["/dir/0", "/dir/x"]);
    assert_eq!(
        (edit.old_revision, edit.new_revision),
        (old.revision(), new.revision())
    );
}
