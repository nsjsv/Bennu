use std::fs;

use super::*;

fn tag(name: &str) -> TagName {
    TagName::parse(name).unwrap()
}

fn gray(name: &str) -> Tag {
    colored(name, TagColor::Gray)
}

fn colored(name: &str, color: TagColor) -> Tag {
    Tag {
        name: tag(name),
        color,
    }
}

fn names(tags: &[Tag]) -> Vec<&str> {
    tags.iter().map(|tag| tag.name.as_str()).collect()
}

fn raw_value(path: &Path) -> Option<Vec<u8>> {
    xattr::get(path, TAGS_ATTRIBUTE).unwrap()
}

fn raw_colors(path: &Path) -> Option<String> {
    xattr::get(path, TAG_COLORS_ATTRIBUTE)
        .unwrap()
        .map(|bytes| String::from_utf8(bytes).unwrap())
}

fn file_with(names: &[u8], colors: Option<&str>) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("file.txt");
    fs::write(&path, b"x").unwrap();
    if !names.is_empty() {
        xattr::set(&path, TAGS_ATTRIBUTE, names).unwrap();
    }
    if let Some(colors) = colors {
        xattr::set(&path, TAG_COLORS_ATTRIBUTE, colors.as_bytes()).unwrap();
    }
    (directory, path)
}

fn change(path: &Path, edits: &[TagEdit]) -> TagChangeReport {
    change_tags(std::slice::from_ref(&path.to_path_buf()), edits)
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
    let read = value.tags.iter().map(TagName::as_str).collect::<Vec<_>>();
    assert_eq!(read, ["Work", "home"]);
    assert!(value.foreign.is_empty());
}

#[test]
fn items_we_cannot_read_survive_a_rewrite() {
    let (_directory, path) = file_with(b"a,\x01odd,\xff\xfe", None);
    change(
        &path,
        &[TagEdit::Remove(gray("a")), TagEdit::Add(gray("b"))],
    );
    assert_eq!(raw_value(&path).unwrap(), b"b,\x01odd,\xff\xfe");
}

#[test]
fn adding_and_removing_compare_names_without_case() {
    let (_directory, path) = file_with(b"Work,home", None);
    change(
        &path,
        &[
            TagEdit::Add(gray("WORK")),
            TagEdit::Add(gray("new")),
            TagEdit::Remove(gray("HOME")),
        ],
    );
    assert_eq!(names(&read_tags(&path).unwrap()), ["Work", "new"]);
}

/// 别的程序只写名字：读出来是灰色；颜色属性里名字已经不在的行、写错的行不认。
#[test]
fn tags_without_a_recorded_color_are_gray() {
    let (_directory, path) = file_with(b"from-elsewhere,Work", Some("work\tblue\ngone\tred\nbad"));
    assert_eq!(
        read_tags(&path).unwrap(),
        [gray("from-elsewhere"), colored("Work", TagColor::Blue)]
    );
}

/// 一个文件上同一个名字只有一种颜色：加蓝的就把红的换掉；名字属性不动，别的程序看不出变化。
#[test]
fn adding_a_name_in_another_color_recolors_it_on_that_file() {
    let (_directory, path) = file_with(b"work,home", Some("work\tred"));

    let report = change(&path, &[TagEdit::Add(colored("work", TagColor::Blue))]);

    assert_eq!(
        report.changed[0].1,
        [colored("work", TagColor::Blue), gray("home")]
    );
    assert_eq!(raw_value(&path).unwrap(), b"work,home");
    assert_eq!(raw_colors(&path).unwrap(), "work\tblue");
}

/// 去掉要名字和颜色都对上：去蓝「work」不碰红的。全灰时没有颜色属性。
#[test]
fn removing_needs_the_same_color_and_gray_tags_store_no_color() {
    let (_directory, path) = file_with(b"work,home", Some("work\tred"));

    assert_eq!(
        change(&path, &[TagEdit::Remove(colored("work", TagColor::Blue))]),
        TagChangeReport::default()
    );
    change(&path, &[TagEdit::Remove(colored("WORK", TagColor::Red))]);

    assert_eq!(read_tags(&path).unwrap(), [gray("home")]);
    assert_eq!(raw_colors(&path), None);
}

/// 只在一部分文件上的标签换颜色：带着的换，没带的不多出来，同名别的颜色不动。
#[test]
fn recoloring_changes_only_files_that_carry_that_tag() {
    let mut red_work = vec![colored("work", TagColor::Red), gray("home")];
    let mut blue_work = vec![colored("work", TagColor::Blue)];
    let mut plain = vec![gray("home")];
    let edits = [TagEdit::Recolor(
        colored("WORK", TagColor::Red),
        TagColor::Green,
    )];

    for tags in [&mut red_work, &mut blue_work, &mut plain] {
        apply_tag_edits(tags, &edits);
    }

    assert_eq!(red_work, [colored("work", TagColor::Green), gray("home")]);
    assert_eq!(blue_work, [colored("work", TagColor::Blue)]);
    assert_eq!(plain, [gray("home")]);
}

/// 一串编辑按顺序作用：先去后加还在，先加后去就没了。
#[test]
fn edits_apply_in_order() {
    let red = colored("work", TagColor::Red);
    let mut readded = vec![red.clone()];
    apply_tag_edits(
        &mut readded,
        &[TagEdit::Remove(red.clone()), TagEdit::Add(red.clone())],
    );
    let mut dropped = Vec::new();
    apply_tag_edits(
        &mut dropped,
        &[TagEdit::Add(red.clone()), TagEdit::Remove(red.clone())],
    );

    assert_eq!(readded, [red]);
    assert_eq!(dropped, []);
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

    let report = change(&path, &[TagEdit::Add(colored("工作", TagColor::Red))]);

    assert!(report.failed.is_empty());
    assert_eq!(report.changed.len(), 1);
    assert_eq!(names(&report.changed[0].1), ["from-elsewhere", "工作"]);
    assert_eq!(raw_value(&path).unwrap(), "from-elsewhere,工作".as_bytes());
    assert_eq!(raw_colors(&path).unwrap(), "工作\tred");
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

    let report = change(&path, &[TagEdit::Remove(gray("ONLY"))]);

    assert_eq!(report.changed, vec![(path.clone(), Vec::new())]);
    assert_eq!(raw_value(&path), None);
}

#[test]
fn a_change_that_alters_nothing_does_not_write() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("same.txt");
    fs::write(&path, b"x").unwrap();
    xattr::set(&path, TAGS_ATTRIBUTE, b"a").unwrap();

    let report = change(
        &path,
        &[TagEdit::Add(gray("A")), TagEdit::Remove(gray("missing"))],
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

    let report = change(&link, &[TagEdit::Add(gray("linked"))]);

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
        &[TagEdit::Add(gray("a"))],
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

        let retagged = original.with_tags(vec![gray("new")]);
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
