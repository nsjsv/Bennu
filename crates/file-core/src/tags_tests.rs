use std::fs;

use super::*;

fn tag(name: &str) -> TagName {
    TagName::parse(name).unwrap()
}

fn names(tags: &[TagName]) -> Vec<&str> {
    tags.iter().map(TagName::as_str).collect()
}

fn raw_value(path: &Path) -> Option<Vec<u8>> {
    xattr::get(path, TAGS_ATTRIBUTE).unwrap()
}

#[test]
fn tag_names_are_trimmed_and_reject_separators_and_control_characters() {
    assert_eq!(tag("  工作 ").as_str(), "工作");
    assert_eq!(tag("a/b").as_str(), "a/b");
    assert_eq!(TagName::parse("  "), Err(TagNameError::Empty));
    assert_eq!(TagName::parse("a,b"), Err(TagNameError::ContainsComma));
    assert_eq!(TagName::parse("a\nb"), Err(TagNameError::ContainsControl));
    assert_eq!(
        TagName::parse(&"x".repeat(MAX_TAG_NAME_BYTES + 1)),
        Err(TagNameError::TooLong)
    );
}

#[test]
fn values_written_by_other_programs_are_split_trimmed_and_deduplicated() {
    let value = TagsValue::parse(b" Work, home,,work ,");
    assert_eq!(names(&value.tags), ["Work", "home"]);
    assert!(value.foreign.is_empty());
}

#[test]
fn items_we_cannot_read_survive_a_rewrite() {
    let mut value = TagsValue::parse(b"a,\x01odd,\xff\xfe");
    assert_eq!(names(&value.tags), ["a"]);
    value.apply(&TagChange {
        add: vec![tag("b")],
        remove: vec![tag("a")],
    });
    assert_eq!(value.format().unwrap(), b"b,\x01odd,\xff\xfe");
}

#[test]
fn adding_and_removing_compare_names_without_case() {
    let mut value = TagsValue::parse(b"Work,home");
    value.apply(&TagChange {
        add: vec![tag("WORK"), tag("new")],
        remove: vec![tag("HOME")],
    });
    assert_eq!(names(&value.tags), ["Work", "new"]);
}

#[test]
fn reading_a_file_without_tags_gives_none() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("plain.txt");
    fs::write(&path, b"x").unwrap();
    assert_eq!(read_tags(&path), Ok(Vec::new()));
}

#[test]
fn changes_are_written_to_the_shared_attribute_and_read_back() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("report.pdf");
    fs::write(&path, b"x").unwrap();
    xattr::set(&path, TAGS_ATTRIBUTE, b"from-elsewhere").unwrap();

    let report = change_tags(
        std::slice::from_ref(&path),
        &TagChange {
            add: vec![tag("工作")],
            remove: Vec::new(),
        },
    );

    assert!(report.failed.is_empty());
    assert_eq!(report.changed.len(), 1);
    assert_eq!(names(&report.changed[0].1), ["from-elsewhere", "工作"]);
    assert_eq!(raw_value(&path).unwrap(), "from-elsewhere,工作".as_bytes());
    assert_eq!(
        names(&read_tags(&path).unwrap()),
        ["from-elsewhere", "工作"]
    );
}

#[test]
fn removing_the_last_tag_deletes_the_attribute() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("note.txt");
    fs::write(&path, b"x").unwrap();
    xattr::set(&path, TAGS_ATTRIBUTE, b"only").unwrap();

    let report = change_tags(
        std::slice::from_ref(&path),
        &TagChange {
            add: Vec::new(),
            remove: vec![tag("ONLY")],
        },
    );

    assert_eq!(report.changed, vec![(path.clone(), Vec::new())]);
    assert_eq!(raw_value(&path), None);
}

#[test]
fn a_change_that_alters_nothing_does_not_write() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("same.txt");
    fs::write(&path, b"x").unwrap();
    xattr::set(&path, TAGS_ATTRIBUTE, b"a").unwrap();

    let report = change_tags(
        std::slice::from_ref(&path),
        &TagChange {
            add: vec![tag("A")],
            remove: vec![tag("missing")],
        },
    );

    assert_eq!(report, TagChangeReport::default());
}

#[test]
fn symlinks_carry_the_tags_of_their_target() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("target.txt");
    let link = directory.path().join("link.txt");
    fs::write(&target, b"x").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let report = change_tags(
        std::slice::from_ref(&link),
        &TagChange {
            add: vec![tag("linked")],
            remove: Vec::new(),
        },
    );

    assert!(report.failed.is_empty());
    assert_eq!(names(&read_tags(&target).unwrap()), ["linked"]);
}

#[test]
fn failures_are_reported_per_file_with_their_reason() {
    let directory = tempfile::tempdir().unwrap();
    let present = directory.path().join("present.txt");
    let missing = directory.path().join("missing.txt");
    fs::write(&present, b"x").unwrap();

    let report = change_tags(
        &[missing.clone(), present.clone()],
        &TagChange {
            add: vec![tag("a")],
            remove: Vec::new(),
        },
    );

    assert_eq!(report.failed, vec![(missing, TagAccessError::Missing)]);
    assert_eq!(report.changed.len(), 1);
}

#[test]
fn file_systems_without_user_attributes_are_named_as_such() {
    for (errno, expected) in [
        (libc::ENOTSUP, TagAccessError::Unsupported),
        (libc::EACCES, TagAccessError::PermissionDenied),
        (libc::EROFS, TagAccessError::PermissionDenied),
        (libc::E2BIG, TagAccessError::TooLarge),
        (libc::ENOSPC, TagAccessError::TooLarge),
    ] {
        assert_eq!(
            TagAccessError::from_io(&io::Error::from_raw_os_error(errno)),
            expected
        );
    }
}

mod entries {
    use std::ffi::OsString;

    use super::*;
    use crate::directory_metadata::DiscoveredDirectoryEntry;
    use crate::entry::{read_entry_tags, FileKind};

    fn discovered(path: &Path) -> DiscoveredDirectoryEntry {
        DiscoveredDirectoryEntry::new(
            path.to_path_buf(),
            OsString::from(path.file_name().unwrap()),
            FileKind::File,
            false,
            false,
        )
    }

    /// 10 万条的目录里每条都有这个格子：别让它把记录撑大一截。
    #[test]
    fn the_tags_cell_costs_sixteen_bytes_per_entry() {
        assert_eq!(std::mem::size_of::<crate::entry_record::TagsCell>(), 16);
    }

    #[test]
    fn listed_entries_are_not_read_until_asked_and_then_seen_by_every_handle() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.txt");
        fs::write(&path, b"x").unwrap();
        xattr::set(&path, TAGS_ATTRIBUTE, b"one,two").unwrap();
        let entry = discovered(&path);
        let shown = entry.display_entry();
        let other_handle = entry.display_entry();
        assert_eq!(shown.tags(), None);

        read_entry_tags(std::slice::from_ref(&shown));

        assert_eq!(names(other_handle.tags().unwrap()), ["one", "two"]);
    }

    #[test]
    fn untagged_and_unreadable_entries_read_as_no_tags() {
        let directory = tempfile::tempdir().unwrap();
        let plain = discovered(&directory.path().join("plain.txt")).display_entry();
        fs::write(plain.path(), b"x").unwrap();
        let vanished = discovered(&directory.path().join("gone.txt")).display_entry();

        read_entry_tags(&[plain.clone(), vanished.clone()]);

        assert_eq!(plain.tags(), Some(&[][..]));
        assert_eq!(vanished.tags(), Some(&[][..]));
    }

    #[test]
    fn renaming_keeps_tags_and_known_tags_replace_only_that_handle() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.txt");
        fs::write(&path, b"x").unwrap();
        xattr::set(&path, TAGS_ATTRIBUTE, b"keep").unwrap();
        let mut entry = discovered(&path).display_entry();
        read_entry_tags(std::slice::from_ref(&entry));
        let original = entry.clone();

        entry.relocate(directory.path().join("b.txt"));
        assert_eq!(names(entry.tags().unwrap()), ["keep"]);

        let retagged = original.with_tags(vec![tag("new")]);
        assert_eq!(names(retagged.tags().unwrap()), ["new"]);
        assert_eq!(names(original.tags().unwrap()), ["keep"]);
        assert_ne!(retagged, original);
        assert_eq!(retagged.path(), original.path());
    }

    #[test]
    fn archive_members_have_no_tags_without_reading() {
        let member = DiscoveredDirectoryEntry::with_archive_member_metadata(
            PathBuf::from("/nowhere/a.zip/inner.txt"),
            OsString::from("inner.txt"),
            FileKind::File,
            false,
            1,
            None,
        );
        assert_eq!(member.display_entry().tags(), Some(&[][..]));
    }
}
