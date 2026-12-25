use super::*;
use std::fs;
use tempfile::tempdir;

use super::super::entry_moves::ObjectIdentity;
use super::super::rename_noreplace::NoReplaceRenameError;
use crate::entry_naming::InvalidEntryName;
use crate::ops::fake_entry_filesystem::{fake_path, is_temporary_name, FakeDirectory};

fn item(from: &Path, to: &Path) -> BatchRenameItem {
    BatchRenameItem {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
    }
}

fn fake_item(from: &str, to: &str) -> BatchRenameItem {
    item(&fake_path(from), &fake_path(to))
}

/// a(对象 1) → x、b(对象 2) → y。
fn two_item_directory() -> (FakeDirectory, Vec<BatchRenameItem>) {
    let directory = FakeDirectory::new(&[("a", 1), ("b", 2)]);
    (directory, vec![fake_item("a", "x"), fake_item("b", "y")])
}

fn assert_failed_rename(
    cause: &FileError,
    from: impl Fn(&Path) -> bool,
    to: impl Fn(&Path) -> bool,
) {
    match cause {
        FileError::Rename {
            from: cause_from,
            to: cause_to,
            ..
        } => {
            assert!(from(cause_from), "unexpected source {cause_from:?}");
            assert!(to(cause_to), "unexpected target {cause_to:?}");
        }
        other => panic!("unexpected cause: {other:?}"),
    }
}

fn is_y(path: &Path) -> bool {
    path == fake_path("y")
}

fn incomplete(error: &FileError) -> (&FileError, &[UnrestoredEntry]) {
    match error {
        FileError::EntryMovesIncomplete {
            cause, unrestored, ..
        } => (cause, unrestored),
        other => panic!("expected an incomplete rollback, got {other:?}"),
    }
}

#[test]
fn swapped_names_go_through_temporary_names() {
    let mut directory = FakeDirectory::new(&[("a", 1), ("b", 2)]);

    let completed = run_batch_rename(
        &mut directory,
        vec![fake_item("a", "b"), fake_item("b", "a")],
    )
    .unwrap();

    assert_eq!(completed.len(), 2);
    assert_eq!(directory.names(), ["a", "b"]);
    assert_eq!(directory.object_at("a"), Some(2));
    assert_eq!(directory.object_at("b"), Some(1));
}

#[test]
fn case_only_rename_works_on_a_case_insensitive_filesystem() {
    let mut directory = FakeDirectory::new(&[("a.txt", 1), ("b.txt", 2)]).case_insensitive();

    run_batch_rename(
        &mut directory,
        vec![fake_item("a.txt", "A.txt"), fake_item("b.txt", "B.txt")],
    )
    .unwrap();

    assert_eq!(directory.names(), ["A.txt", "B.txt"]);
}

#[test]
fn target_held_by_an_entry_outside_the_batch_is_rejected_before_any_rename() {
    let mut directory = FakeDirectory::new(&[("a", 1), ("b", 2), ("y", 9)]);
    let (_, items) = two_item_directory();

    let error = run_batch_rename(&mut directory, items).unwrap_err();

    assert!(matches!(error, FileError::EntryNameTaken { path } if path == fake_path("y")));
    assert_eq!(directory.names(), ["a", "b", "y"]);
}

#[test]
fn another_hard_link_name_is_reported_as_taken_and_rolled_back() {
    let mut directory = FakeDirectory::new(&[("a", 1), ("b", 1)]);

    let error = run_batch_rename(&mut directory, vec![fake_item("a", "b")]).unwrap_err();

    assert!(matches!(error, FileError::EntryNameTaken { path } if path == fake_path("b")));
    assert_eq!(directory.names(), ["a", "b"]);
}

#[test]
fn illegal_target_names_are_rejected_before_any_rename() {
    for (target, expected) in [
        ("..", InvalidEntryName::ParentDirectory),
        ("nul\0", InvalidEntryName::ContainsNul),
    ] {
        let (mut directory, _) = two_item_directory();

        let error = run_batch_rename(&mut directory, vec![fake_item("a", target)]).unwrap_err();

        assert!(
            matches!(error, FileError::InvalidEntryName { reason, .. } if reason == expected),
            "{target:?}: {error:?}"
        );
        assert_eq!(directory.names(), ["a", "b"]);
    }
}

#[test]
fn unsupported_no_replace_renames_every_item() {
    let (mut directory, items) = two_item_directory();
    directory.unsupported = true;

    run_batch_rename(&mut directory, items).unwrap();

    assert_eq!(directory.names(), ["x", "y"]);
}

#[test]
fn unsupported_no_replace_swaps_names_without_replacing_anything() {
    let mut directory = FakeDirectory::new(&[("a", 1), ("b", 2)]);
    directory.unsupported = true;

    run_batch_rename(
        &mut directory,
        vec![fake_item("a", "b"), fake_item("b", "a")],
    )
    .unwrap();

    assert_eq!(directory.names(), ["a", "b"]);
    assert_eq!(directory.object_at("a"), Some(2));
    assert_eq!(directory.object_at("b"), Some(1));
}

/// 挨个让位的(1→2、2→3……)按顺序直接改,只有真正绕圈的才过临时名,而且一次只有一项停在上面。
#[test]
fn only_a_loop_of_names_goes_through_one_temporary_name() {
    use std::cell::Cell;
    use std::rc::Rc;

    let names = (1..=50)
        .map(|number| number.to_string())
        .collect::<Vec<_>>();
    let mut entries = names
        .iter()
        .zip(1..)
        .map(|(name, object)| (name.as_str(), object))
        .collect::<Vec<_>>();
    entries.extend([("a", 100), ("b", 101), ("c", 102), ("d", 103)]);
    let mut directory = FakeDirectory::new(&entries);
    let parked = Rc::new(Cell::new((0, 0)));
    let seen = Rc::clone(&parked);
    directory.fail_when = Box::new(move |from, to| {
        let (mut now, mut total) = seen.get();
        if is_temporary_name(to) {
            (now, total) = (now + 1, total + 1);
        }
        if is_temporary_name(from) {
            now -= 1;
        }
        assert!(now <= 1);
        seen.set((now, total));
        false
    });

    let mut items = (1..=50)
        .map(|number| fake_item(&number.to_string(), &(number + 1).to_string()))
        .collect::<Vec<_>>();
    items.extend([
        fake_item("a", "b"),
        fake_item("b", "a"),
        fake_item("c", "d"),
        fake_item("d", "c"),
    ]);
    run_batch_rename(&mut directory, items).unwrap();

    assert_eq!(parked.get(), (0, 2));
    for number in 1..=50 {
        assert_eq!(directory.object_at(&(number + 1).to_string()), Some(number));
    }
    assert_eq!(directory.object_at("1"), None);
    assert_eq!(directory.object_at("b"), Some(100));
    assert_eq!(directory.object_at("c"), Some(103));
}

#[test]
fn fully_rolled_back_failure_reports_only_the_original_cause() {
    let (mut directory, items) = two_item_directory();
    directory.fail_when = Box::new(|_, to| to == fake_path("y"));

    let error = run_batch_rename(&mut directory, items).unwrap_err();

    assert_failed_rename(&error, |from| from == fake_path("b"), is_y);
    assert_eq!(directory.names(), ["a", "b"]);
    assert_eq!(directory.object_at("a"), Some(1));
    assert_eq!(directory.object_at("b"), Some(2));
}

#[test]
fn an_item_that_cannot_go_back_is_reported_at_its_new_name() {
    let (mut directory, items) = two_item_directory();
    directory.fail_when = Box::new(|from, to| to == fake_path("y") || from == fake_path("x"));

    let error = run_batch_rename(&mut directory, items).unwrap_err();

    let (cause, unrestored) = incomplete(&error);
    assert_failed_rename(cause, |from| from == fake_path("b"), is_y);
    assert_eq!(unrestored.len(), 1);
    assert_eq!(unrestored[0].original, fake_path("a"));
    assert_eq!(unrestored[0].current, fake_path("x"));
    assert_eq!(directory.object_at("x"), Some(1));
    assert_eq!(directory.object_at("b"), Some(2));
}

/// 互换做到一半失败、又回不去:说清文件此刻在哪个隐藏的临时名上,名字里认得出是谁。
#[test]
fn a_failed_swap_reports_the_item_left_at_its_temporary_name() {
    let mut directory = FakeDirectory::new(&[("a", 1), ("b", 2)]);
    directory.fail_when = Box::new(|from, _| is_temporary_name(from));

    let error = run_batch_rename(
        &mut directory,
        vec![fake_item("a", "b"), fake_item("b", "a")],
    )
    .unwrap_err();

    let (cause, unrestored) = incomplete(&error);
    assert_failed_rename(cause, is_temporary_name, |to| to == fake_path("b"));
    assert_eq!(unrestored.len(), 1);
    assert_eq!(unrestored[0].original, fake_path("a"));
    let left_at = unrestored[0].current.file_name().unwrap().to_str().unwrap();
    assert!(left_at.starts_with(".a.bennu-rename-"), "{left_at}");
    assert_eq!(directory.object_at(left_at), Some(1));
    assert_eq!(directory.object_at("b"), Some(2));

    let message = error.to_string();
    assert!(message.starts_with(&cause.to_string()));
    assert!(message.contains(&format!(
        "{:?} -> {:?}",
        unrestored[0].original, unrestored[0].current
    )));
}

/// 真实文件系统,在第一次改名成功后于 `intruder` 处放一个文件,模拟执行期间
/// 别的程序新建了同名条目。
struct IntruderAfterFirstRename {
    intruder: PathBuf,
    placed: bool,
}

impl EntryFilesystem for IntruderAfterFirstRename {
    fn rename_noreplace(&mut self, from: &Path, to: &Path) -> Result<(), NoReplaceRenameError> {
        SystemEntryFilesystem.rename_noreplace(from, to)?;
        if !self.placed {
            fs::write(&self.intruder, b"intruder").unwrap();
            self.placed = true;
        }
        Ok(())
    }

    fn object_identity(&mut self, path: &Path) -> io::Result<ObjectIdentity> {
        SystemEntryFilesystem.object_identity(path)
    }
}

fn directory_names(directory: &Path) -> Vec<String> {
    let mut names = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

#[test]
fn target_created_during_the_rename_is_not_replaced() {
    let directory = tempdir().unwrap();
    let path = |name: &str| directory.path().join(name);
    fs::write(path("a.txt"), b"first").unwrap();
    fs::write(path("b.txt"), b"second").unwrap();
    let mut filesystem = IntruderAfterFirstRename {
        intruder: path("y.txt"),
        placed: false,
    };

    let items = vec![
        item(&path("a.txt"), &path("x.txt")),
        item(&path("b.txt"), &path("y.txt")),
    ];
    let error = run_batch_rename(&mut filesystem, items).unwrap_err();

    assert!(matches!(error, FileError::EntryNameTaken { path: taken } if taken == path("y.txt")));
    assert_eq!(fs::read(path("a.txt")).unwrap(), b"first");
    assert_eq!(fs::read(path("b.txt")).unwrap(), b"second");
    assert_eq!(fs::read(path("y.txt")).unwrap(), b"intruder");
    assert_eq!(
        directory_names(directory.path()),
        ["a.txt", "b.txt", "y.txt"]
    );
}

#[test]
fn rotating_names_keeps_every_file() {
    let directory = tempdir().unwrap();
    let path = |name: &str| directory.path().join(name);
    for name in ["a", "b", "c"] {
        fs::write(path(name), name).unwrap();
    }

    run_batch_rename(
        &mut SystemEntryFilesystem,
        vec![
            item(&path("a"), &path("b")),
            item(&path("b"), &path("c")),
            item(&path("c"), &path("a")),
        ],
    )
    .unwrap();

    assert_eq!(fs::read(path("b")).unwrap(), b"a");
    assert_eq!(fs::read(path("c")).unwrap(), b"b");
    assert_eq!(fs::read(path("a")).unwrap(), b"c");
    assert_eq!(directory_names(directory.path()), ["a", "b", "c"]);
}

#[test]
fn renaming_onto_an_existing_file_outside_the_batch_changes_nothing() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("a.txt");
    let target = directory.path().join("b.txt");
    fs::write(&source, b"source").unwrap();
    fs::write(&target, b"target").unwrap();

    let error =
        run_batch_rename(&mut SystemEntryFilesystem, vec![item(&source, &target)]).unwrap_err();

    assert!(matches!(error, FileError::EntryNameTaken { .. }));
    assert_eq!(fs::read(&source).unwrap(), b"source");
    assert_eq!(fs::read(&target).unwrap(), b"target");
}
