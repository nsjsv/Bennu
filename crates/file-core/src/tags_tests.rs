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

/// 改了的话，写进去的是哪些。
fn change(path: &Path, edits: &[TagEdit]) -> Option<Vec<Tag>> {
    change_file_tags(path, &TagChange::Edits(edits.to_vec()))
        .unwrap()
        .map(|change| change.after)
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
fn every_level_is_trimmed_and_blank_levels_are_dropped() {
    assert_eq!(tag(" 工作 / 发票 ").as_str(), "工作/发票");
    assert_eq!(tag("/工作//发票/").as_str(), "工作/发票");
    assert_eq!(TagName::parse(" / / "), Err(TagNameError::Empty));
}

#[test]
fn a_name_is_in_its_own_branch_and_every_branch_above_it() {
    assert_eq!(
        tag_levels("工作/发票/2026").collect::<Vec<_>>(),
        [
            ("工作", "工作"),
            ("工作/发票", "发票"),
            ("工作/发票/2026", "2026")
        ]
    );
    assert_eq!(tag_levels("工作").collect::<Vec<_>>(), [("工作", "工作")]);
    assert!(tag_in_scope("工作", "工作"));
    assert!(tag_in_scope("工作/发票", "工作"));
    assert!(!tag_in_scope("工作室", "工作"));
    assert!(!tag_in_scope("工作", "工作/发票"));
}

#[test]
fn colors_follow_names_written_with_spaces_around_levels() {
    let (_directory, path) = file_with(b"a / b", Some("a / b\tred"));
    assert_eq!(read_tags(&path).unwrap(), [colored("a/b", TagColor::Red)]);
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
        report.unwrap(),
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
        None
    );
    change(&path, &[TagEdit::Remove(colored("WORK", TagColor::Red))]);

    assert_eq!(read_tags(&path).unwrap(), [gray("home")]);
    assert_eq!(raw_colors(&path), None);
}

/// 别的程序只去掉名字，颜色那一行还留着：之后再加上同名灰色的，不会变回原来的颜色。
#[test]
fn a_color_left_behind_by_another_program_does_not_come_back() {
    for names in [&b""[..], b"home"] {
        let (_directory, path) = file_with(names, Some("work\tred"));

        change(&path, &[TagEdit::Add(gray("work"))]);

        assert!(read_tags(&path).unwrap().contains(&gray("work")));
    }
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

    assert_eq!(names(&report.unwrap()), ["from-elsewhere", "工作"]);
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

    assert_eq!(report, Some(Vec::new()));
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

    assert_eq!(report, None);
}

#[test]
fn symlinks_carry_the_tags_of_their_target() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("target.txt");
    let link = directory.path().join("link.txt");
    fs::write(&target, b"x").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let report = change(&link, &[TagEdit::Add(gray("linked"))]);

    assert_eq!(names(&report.unwrap()), ["linked"]);
    assert_eq!(names(&read_tags(&target).unwrap()), ["linked"]);
}

#[test]
fn a_missing_file_says_so() {
    let directory = tempfile::tempdir().unwrap();
    assert_eq!(
        change_file_tags(
            &directory.path().join("missing.txt"),
            &TagChange::Edits(vec![TagEdit::Add(gray("a"))]),
        ),
        Err(AttributeAccessError::Missing)
    );
}

fn branch(name: &str, color: Option<TagColor>) -> TagBranch {
    TagBranch {
        name: tag(name),
        color,
    }
}

/// 改名连下层一起换，名字只是开头一样的（「工作室」）、别的颜色的不动。
#[test]
fn renaming_a_branch_carries_the_levels_below_it() {
    let tags = [
        colored("Work", TagColor::Red),
        colored("work/发票/2026", TagColor::Blue),
        gray("workshop"),
    ];
    let to = tag("公司/旧");
    assert_eq!(
        renamed_tags(&tags, &branch("work", None), &to).unwrap(),
        [
            colored("公司/旧", TagColor::Red),
            colored("公司/旧/发票/2026", TagColor::Blue),
            gray("workshop"),
        ]
    );
    assert_eq!(
        renamed_tags(&tags, &branch("work", Some(TagColor::Red)), &to).unwrap()[1],
        tags[1]
    );
}

/// 改成文件上已有的名字：一个名字还是只有一种颜色，用改名的那个的。
#[test]
fn renaming_onto_a_name_the_file_has_merges_them() {
    let red = colored("工作", TagColor::Red);
    for tags in [[red.clone(), gray("项目")], [gray("项目"), red]] {
        assert_eq!(
            renamed_tags(&tags, &branch("工作", None), &tag("项目")).unwrap(),
            [colored("项目", TagColor::Red)]
        );
    }
}

#[test]
fn a_level_that_would_get_too_long_is_refused_and_the_file_is_left_alone() {
    let long = "x".repeat(MAX_TAG_NAME_BYTES - 2);
    let (_directory, path) = file_with(format!("a/{long}").as_bytes(), None);
    let rename = TagChange::Rename {
        branch: branch("a", None),
        to: tag("much longer"),
    };
    assert!(matches!(
        change_file_tags(&path, &rename),
        Err(AttributeAccessError::Other(_))
    ));
    assert_eq!(raw_value(&path).unwrap(), format!("a/{long}").as_bytes());
}

/// 撤销恢复成原来的样子，先后也一样；之后在别处又加的留着。
#[test]
fn undoing_a_change_gives_back_the_old_tags_and_keeps_later_ones() {
    let (_directory, path) = file_with(b"a,work,b", Some("work	red"));
    let before = read_tags(&path).unwrap();
    let removed = change_file_tags(&path, &TagChange::Remove(branch("work", None)))
        .unwrap()
        .unwrap();
    let undo = removed.reversed();
    let undone = replay_file_tags(&undo).unwrap().unwrap();
    assert_eq!(read_tags(&path).unwrap(), before);

    replay_file_tags(&undone.reversed()).unwrap();
    change(&path, &[TagEdit::Add(gray("later"))]);
    replay_file_tags(&undo).unwrap();
    assert_eq!(
        read_tags(&path).unwrap(),
        [
            gray("a"),
            gray("b"),
            gray("later"),
            colored("work", TagColor::Red)
        ]
    );
}

mod entries {
    use std::ffi::OsString;

    use super::*;
    use crate::directory_metadata::DiscoveredDirectoryEntry;
    use crate::entry::{read_entry_attributes, DirectoryEntry, FileKind};

    fn discovered(path: &Path) -> DiscoveredDirectoryEntry {
        DiscoveredDirectoryEntry::new(
            path.to_path_buf(),
            OsString::from(path.file_name().unwrap()),
            FileKind::File,
            false,
        )
    }

    fn discovered_folder(path: &Path) -> DiscoveredDirectoryEntry {
        DiscoveredDirectoryEntry::new(
            path.to_path_buf(),
            OsString::from(path.file_name().unwrap()),
            FileKind::Directory,
            false,
        )
    }

    /// 文件夹的样式和标签同一趟读；文件不读样式（也就没有）。
    #[test]
    fn folders_read_their_style_in_the_same_pass_as_tags() {
        let directory = tempfile::tempdir().unwrap();
        let folder_path = directory.path().join("music");
        fs::create_dir(&folder_path).unwrap();
        let file_path = directory.path().join("a.txt");
        fs::write(&file_path, b"x").unwrap();
        for path in [&folder_path, &file_path] {
            xattr::set(
                path,
                crate::folder_style::FOLDER_STYLE_ATTRIBUTE,
                b"color\0blue\0",
            )
            .unwrap();
        }
        let folder = discovered_folder(&folder_path).display_entry();
        let file = discovered(&file_path).display_entry();
        assert_eq!(folder.folder_style(), None);

        read_entry_attributes(&[folder.clone(), file.clone()]);

        assert_eq!(folder.folder_style().unwrap().color, Some(TagColor::Blue));
        assert!(file.folder_style().unwrap().is_default());
    }

    /// 封面图在才有封面（带着它的版本）；删了就没有，显示默认图标。
    #[test]
    fn a_cover_counts_only_while_the_picture_is_there() {
        let directory = tempfile::tempdir().unwrap();
        let picture = directory.path().join("cover.png");
        fs::write(&picture, b"png bytes").unwrap();
        let mut value = b"cover\0".to_vec();
        value.extend_from_slice(picture.as_os_str().as_encoded_bytes());
        value.push(0);
        let folders = ["kept", "lost"].map(|name| {
            let path = directory.path().join(name);
            fs::create_dir(&path).unwrap();
            xattr::set(&path, crate::folder_style::FOLDER_STYLE_ATTRIBUTE, &value).unwrap();
            discovered_folder(&path).display_entry()
        });

        read_entry_attributes(&folders[..1]);
        fs::remove_file(&picture).unwrap();
        read_entry_attributes(&folders[1..]);

        let cover = folders[0].folder_cover().expect("picture was there");
        assert_eq!((cover.path.as_path(), cover.len), (picture.as_path(), 9));
        assert_eq!(folders[1].folder_cover(), None);
        assert_eq!(
            folders[1].folder_style().unwrap().icon,
            Some(crate::ChosenIcon::Picture(picture))
        );
    }

    fn folder_with_directory_file(
        parent: &Path,
        name: &str,
        directory_file: &str,
    ) -> DirectoryEntry {
        let path = parent.join(name);
        fs::create_dir(&path).unwrap();
        fs::write(path.join(".directory"), directory_file).unwrap();
        fs::write(path.join("pic.png"), b"png bytes").unwrap();
        discovered_folder(&path).display_entry()
    }

    /// `.directory` 里写的图片当封面：绝对路径、`./` 开头的相对路径；图标主题名、`../`、别的组里的
    /// `Icon=`、图不在的都不算。只有这样的封面也算读到了东西（要重画、排缩略图）。
    #[test]
    fn a_directory_file_picture_is_the_cover_of_a_folder_without_one() {
        let directory = tempfile::tempdir().unwrap();
        let elsewhere = directory.path().join("elsewhere.png");
        fs::write(&elsewhere, b"png").unwrap();
        let absolute = folder_with_directory_file(
            directory.path(),
            "absolute",
            &format!("[Desktop Entry]\nIcon = {}\n", elsewhere.display()),
        );
        let relative = folder_with_directory_file(
            directory.path(),
            "relative",
            "[Dolphin]\nViewMode=1\r\n\r\n[Desktop Entry]\r\nType=Directory\r\nIcon=./pic.png\r\n",
        );
        let not_pictures = [
            ("themed", "[Desktop Entry]\nIcon=folder-music\n"),
            ("parent", "[Desktop Entry]\nIcon=../absolute/pic.png\n"),
            (
                "other_group",
                "[Settings]\nIcon=./pic.png\n[Desktop Entry]\nType=Directory\n",
            ),
            ("missing", "[Desktop Entry]\nIcon=./gone.png\n"),
        ]
        .map(|(name, text)| folder_with_directory_file(directory.path(), name, text));

        assert!(read_entry_attributes(&[absolute.clone(), relative.clone()]));
        assert!(!read_entry_attributes(&not_pictures));

        assert_eq!(absolute.folder_cover().unwrap().path, elsewhere);
        assert_eq!(
            relative.folder_cover().unwrap().path,
            relative.path().join("pic.png")
        );
        assert!(relative.folder_style().unwrap().is_default());
        for folder in &not_pictures {
            assert_eq!(folder.folder_cover(), None, "{}", folder.path().display());
        }
    }

    /// 别人文件夹里的 `.directory` 是个管道：不能等它有人写，当没有。
    #[test]
    fn a_directory_file_that_is_a_pipe_is_not_waited_on() {
        let directory = tempfile::tempdir().unwrap();
        let fifo = directory.path().join(".directory");
        let fifo = std::ffi::CString::new(fifo.into_os_string().into_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        let folder = discovered_folder(directory.path()).display_entry();

        assert!(!read_entry_attributes(std::slice::from_ref(&folder)));
        assert_eq!(folder.folder_cover(), None);
    }

    /// 这里设的封面盖过 `.directory` 的；它的图没了才轮到 `.directory` 的。
    #[test]
    fn our_cover_wins_over_the_directory_file_while_its_picture_is_there() {
        let directory = tempfile::tempdir().unwrap();
        let ours = directory.path().join("ours.png");
        fs::write(&ours, b"png").unwrap();
        let mut value = b"cover\0".to_vec();
        value.extend_from_slice(ours.as_os_str().as_encoded_bytes());
        value.push(0);
        let folders = ["kept", "lost"].map(|name| {
            let folder = folder_with_directory_file(
                directory.path(),
                name,
                "[Desktop Entry]\nIcon=./pic.png\n",
            );
            xattr::set(
                folder.path(),
                crate::folder_style::FOLDER_STYLE_ATTRIBUTE,
                &value,
            )
            .unwrap();
            folder
        });

        read_entry_attributes(&folders[..1]);
        fs::remove_file(&ours).unwrap();
        read_entry_attributes(&folders[1..]);

        assert_eq!(folders[0].folder_cover().unwrap().path, ours);
        assert_eq!(
            folders[1].folder_cover().unwrap().path,
            folders[1].path().join("pic.png")
        );
    }

    /// 在这里选了主题里的图标，`.directory` 里的图片就不再顶上来。
    #[test]
    fn a_themed_icon_wins_over_the_directory_file() {
        let directory = tempfile::tempdir().unwrap();
        let folder = folder_with_directory_file(
            directory.path(),
            "games",
            "[Desktop Entry]\nIcon=./pic.png\n",
        );
        let value = b"icon\0folder-games\0";
        xattr::set(
            folder.path(),
            crate::folder_style::FOLDER_STYLE_ATTRIBUTE,
            value,
        )
        .unwrap();

        read_entry_attributes(std::slice::from_ref(&folder));

        assert_eq!(folder.folder_cover(), None);
        assert_eq!(
            folder.folder_style().unwrap().icon,
            Some(crate::ChosenIcon::Themed("folder-games".into()))
        );
    }

    /// 换上已知标签时，还没读过的文件夹不能被当成「没有样式」：整个留着，显示时再读。
    #[test]
    fn known_tags_do_not_hide_an_unread_folder_style() {
        let directory = tempfile::tempdir().unwrap();
        let folder_path = directory.path().join("work");
        fs::create_dir(&folder_path).unwrap();
        xattr::set(
            &folder_path,
            crate::folder_style::FOLDER_STYLE_ATTRIBUTE,
            b"emblem\0code\0",
        )
        .unwrap();
        let unread = discovered_folder(&folder_path).display_entry();

        let retagged = unread.with_tags(vec![gray("new")]);
        assert_eq!(retagged.tags(), None);
        read_entry_attributes(std::slice::from_ref(&retagged));
        assert_eq!(
            retagged.folder_style().unwrap().emblem,
            Some(crate::folder_style::FolderEmblem::Code)
        );

        let shown_again = retagged.with_tags(vec![gray("newer")]);
        assert_eq!(names(shown_again.tags().unwrap()), ["newer"]);
        assert_eq!(
            shown_again.folder_style().unwrap().emblem,
            Some(crate::folder_style::FolderEmblem::Code)
        );
    }

    /// 10 万条的目录里每条都有这个格子：别让它把记录撑大一截。
    #[test]
    fn the_attributes_cell_costs_sixteen_bytes_per_entry() {
        assert_eq!(
            std::mem::size_of::<crate::entry_record::AttributesCell>(),
            16
        );
    }

    /// 照片墙要的长宽比塞在小字段的空里，不让每条变大。
    #[test]
    fn knowing_a_photos_shape_costs_nothing_per_entry() {
        use crate::entry_record::{AttributesCell, EntryRecord, FilesystemCell, IdentityCell};
        let others = size_of::<std::path::PathBuf>()
            + size_of::<Option<Box<std::ffi::OsStr>>>()
            + size_of::<FilesystemCell>()
            + size_of::<IdentityCell>()
            + size_of::<std::sync::OnceLock<crate::type_family::NameTypes>>()
            + size_of::<AttributesCell>();
        let room = size_of::<EntryRecord>() - others;
        assert_eq!(room, 4, "类别、隐藏不隐藏、长宽比一共占的");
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

        read_entry_attributes(std::slice::from_ref(&shown));

        assert_eq!(names(other_handle.tags().unwrap()), ["one", "two"]);
    }

    #[test]
    fn untagged_and_unreadable_entries_read_as_no_tags() {
        let directory = tempfile::tempdir().unwrap();
        let plain = discovered(&directory.path().join("plain.txt")).display_entry();
        fs::write(plain.path(), b"x").unwrap();
        let vanished = discovered(&directory.path().join("gone.txt")).display_entry();

        read_entry_attributes(&[plain.clone(), vanished.clone()]);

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
        read_entry_attributes(std::slice::from_ref(&entry));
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

    #[test]
    fn a_name_knows_its_own_level_and_the_ones_around_it() {
        let name = |text: &str| TagName::parse(text).unwrap();
        let invoice = name("工作/2026/发票");
        assert_eq!(invoice.label(), "发票");
        assert_eq!(invoice.above(), Some(name("工作/2026")));
        assert_eq!(name("工作").above(), None);
        assert_eq!(name("工作").below("发票"), Ok(name("工作/发票")));
        assert!(name("工作").below(&"长".repeat(100)).is_err());
    }
}
