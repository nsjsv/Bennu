use super::*;

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn a_style_round_trips_through_the_attribute_and_clearing_removes_it() {
    let directory = folder();
    let path = directory.path().to_path_buf();
    let picture = FolderIcon::Picture(PathBuf::from("/home/me/Pictures/行\n程.jpg"));

    for edit in [
        FolderStyleEdit::Color(Some(TagColor::Blue)),
        FolderStyleEdit::Emblem(Some(FolderEmblem::Music)),
        FolderStyleEdit::Icon(Some(picture.clone())),
    ] {
        let report = change_folder_styles(std::slice::from_ref(&path), &edit);
        assert!(report.failed.is_empty(), "{report:?}");
    }
    assert_eq!(
        read_folder_style(&path).unwrap(),
        FolderStyle {
            color: Some(TagColor::Blue),
            emblem: Some(FolderEmblem::Music),
            icon: Some(picture),
        }
    );

    change_folder_styles(std::slice::from_ref(&path), &FolderStyleEdit::Clear);
    assert!(read_folder_style(&path).unwrap().is_default());
    assert_eq!(xattr::get(&path, FOLDER_STYLE_ATTRIBUTE).unwrap(), None);
}

/// 名字和图片是同一样东西的两种来路：后选的换掉先选的，颜色、小图标留着。
#[test]
fn a_folder_has_one_icon_of_its_own_whichever_way_it_was_chosen() {
    let directory = folder();
    let path = directory.path().to_path_buf();
    let chosen = |icon: Option<FolderIcon>| {
        let report =
            change_folder_styles(std::slice::from_ref(&path), &FolderStyleEdit::Icon(icon));
        assert!(report.failed.is_empty(), "{report:?}");
        read_folder_style(&path).unwrap()
    };
    let color = FolderStyleEdit::Color(Some(TagColor::Blue));
    change_folder_styles(std::slice::from_ref(&path), &color);

    let picture = FolderIcon::Picture("/home/me/trip.jpg".into());
    let themed = FolderIcon::Themed("org.example.Camp".into());
    for icon in [Some(picture), Some(themed), None] {
        let expected = FolderStyle {
            color: Some(TagColor::Blue),
            emblem: None,
            icon: icon.clone(),
        };
        assert_eq!(chosen(icon), expected);
    }
}

/// 几个文件夹一起换颜色：各自的小图标不动；本来就是这个颜色的不写。
#[test]
fn an_edit_touches_only_its_own_part_and_unchanged_folders_are_skipped() {
    let first = folder();
    let second = folder();
    let paths = [first.path().to_path_buf(), second.path().to_path_buf()];
    change_folder_styles(&paths[..1], &FolderStyleEdit::Emblem(Some(FolderEmblem::Code)));
    change_folder_styles(&paths[1..], &FolderStyleEdit::Color(Some(TagColor::Red)));

    let report = change_folder_styles(&paths, &FolderStyleEdit::Color(Some(TagColor::Red)));

    assert_eq!(report.changed.len(), 1);
    assert_eq!(
        read_folder_style(&paths[0]).unwrap(),
        FolderStyle {
            color: Some(TagColor::Red),
            emblem: Some(FolderEmblem::Code),
            icon: None,
        }
    );
}

/// 别人改坏的值只是回到默认：认不得的键、颜色、小图标，相对路径，指到主题外面去的图标名，半截的一对。
#[test]
fn damaged_values_fall_back_to_the_default() {
    assert!(FolderStyle::decode(b"color\0chartreuse\0emblem\0rocket\0cover\0relative.jpg\0").is_default());
    assert!(FolderStyle::decode(b"icon\0../../../home/me/secret\0").is_default());
    assert!(FolderStyle::decode(b"icon\0\0").is_default());
    assert!(FolderStyle::decode(b"color").is_default());
    assert_eq!(
        FolderStyle::decode(b"size\0huge\0color\0green\0emblem"),
        FolderStyle {
            color: Some(TagColor::Green),
            ..FolderStyle::default()
        }
    );
}

#[test]
fn a_missing_folder_is_reported() {
    let report = change_folder_styles(
        &[PathBuf::from("/nonexistent/bennu-folder")],
        &FolderStyleEdit::Color(Some(TagColor::Blue)),
    );
    assert_eq!(report.failed[0].1, AttributeAccessError::Missing);
}
