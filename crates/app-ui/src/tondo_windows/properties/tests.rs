use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tokio_util::sync::CancellationToken;
use tondo::accesskit::Role;
use tondo::{Key, Modifiers};

use super::*;
use crate::app::tags::TagMessage;
use crate::model::{
    FilePropertiesFileDetails, FilePropertiesMessage, FilePropertiesPermissionAccess,
    FilePropertiesPermissions, FilePropertiesTargetSet, Message, PermissionBatchOutcome,
};
use crate::shortcuts::{KeyPress, NamedKey};
use crate::tondo_windows::app::SideWindow;
use crate::tondo_windows::test_window::{save, shots_dir, Opened};
use crate::tondo_windows::WindowsSnapshot;

fn contents(unreadable_entries: u64) -> FilePropertiesDirectoryContents {
    FilePropertiesDirectoryContents {
        file_count: 3,
        directory_count: 1,
        total_size_bytes: 2048,
        total_disk_size_bytes: 4096,
        unreadable_entries,
    }
}

fn file_details(description: Option<&str>) -> FilePropertiesKindDetails {
    FilePropertiesKindDetails::File(FilePropertiesFileDetails {
        mime_type: "image/png".to_owned(),
        description: description.map(str::to_owned),
        default_application: FilePropertiesLookup::Pending,
        media_details: None,
    })
}

fn single(
    details: FilePropertiesKindDetails,
    created: Option<SystemTime>,
) -> FilePropertiesSnapshot {
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    FilePropertiesSnapshot {
        name: "notes.txt".into(),
        location: "/tmp".into(),
        created,
        modified: Some(time),
        accessed: Some(time),
        changed: Some(time),
        size_bytes: 0,
        disk_size_bytes: 0,
        details,
        owner: FilePropertiesOwner {
            user: "alice".to_owned(),
            group: "staff".to_owned(),
        },
        volume: Err("not measured".to_owned()),
        permissions: Some(FilePropertiesPermissions::from_mode(0o644)),
        tags: Ok(Vec::new()),
        folder_style: Ok(file_core::FolderStyle::default()),
    }
}

fn loaded(snapshot: FilePropertiesSnapshot) -> FilePropertiesState {
    FilePropertiesState {
        targets: FilePropertiesTargetSet::single(PathBuf::from("/tmp/notes.txt")),
        load_state: FilePropertiesLoadState::Loaded(FilePropertiesPresentation::Single(snapshot)),
        permission_update: FilePropertiesPermissionUpdate::Idle,
        load_generation: 1,
        load_cancel: CancellationToken::new(),
        unsettled_changes: None,
        folder_style_failure: None,
        icon_picker: None,
    }
}

/// 主窗口开着这份属性时交过去的快照，开出属性窗口。
fn open(properties: FilePropertiesState) -> Opened {
    let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
    browser.properties = Some(properties);
    // 高到整页放得下：要点的都看得见。
    Opened::of(
        WindowsSnapshot::of(&browser).expect("属性窗口开着"),
        SideWindow::Properties,
        (DEFAULT_SIZE.0, 1600),
    )
}

fn folder() -> FilePropertiesState {
    loaded(single(
        FilePropertiesKindDetails::Directory(FilePropertiesDirectoryContentsState::Loaded(
            contents(0),
        )),
        None,
    ))
}

/// 选中三个文件，权限 0755、0644、0600。
fn several_with_different_permissions() -> FilePropertiesState {
    let mut permissions = PermissionSpread::of(FilePropertiesPermissions::from_mode(0o755));
    for mode in [0o644, 0o600] {
        permissions.include(FilePropertiesPermissions::from_mode(mode));
    }
    let snapshot = FilePropertiesAggregateSnapshot {
        target_count: 3,
        file_count: 3,
        directory_count: 0,
        symlink_count: 0,
        other_count: 0,
        total_size_bytes: 2048,
        total_disk_size_bytes: 4096,
        recursive_contents: contents(0),
        common_parent: Some("/tmp".into()),
        common_kind: Some(FileKind::File),
        common_created: None,
        common_modified: None,
        common_accessed: None,
        common_changed: None,
        permissions: Some(permissions),
        permission_baselines: Vec::new(),
    };
    FilePropertiesState {
        targets: FilePropertiesTargetSet::new(
            ["/tmp/a", "/tmp/b", "/tmp/c"].map(PathBuf::from).to_vec(),
        )
        .expect("three paths"),
        load_state: FilePropertiesLoadState::Loaded(FilePropertiesPresentation::Aggregate(
            snapshot,
        )),
        ..folder()
    }
}

/// 调样子用：单个文件、文件夹、几项、在读四种各画深浅两张。默认不跑：
/// `cargo test -p app-ui properties_shots -- --ignored`。
#[test]
#[ignore = "调样子时手动跑"]
fn properties_shots() {
    let dir = shots_dir();
    let cases = [
        (
            "file",
            loaded(single(file_details(Some("PNG image")), None)),
        ),
        ("folder", folder()),
        ("several", several_with_different_permissions()),
    ];
    for (name, properties) in cases {
        for dark in [true, false] {
            let (mut browser, _) = FileBrowser::new(crate::config::default_user_config());
            browser.properties = Some(properties.clone());
            let mut snapshot = WindowsSnapshot::of(&browser).expect("窗口开着");
            snapshot.dark = dark;
            snapshot.theme = match dark {
                true => tondo_ui::Theme::dark(),
                false => tondo_ui::Theme::light(),
            };
            let window = Opened::of(snapshot, SideWindow::Properties, (480, 1400));
            let shade = if dark { "dark" } else { "light" };
            save(
                &window.canvas,
                &dir.join(format!("properties-{name}-{shade}.png")),
            );
        }
    }
}

#[test]
fn toggling_an_access_saves_it_at_once() {
    let mut window = open(loaded(single(file_details(None), None)));
    // 所有者的读、写、执行是头三个开关块。
    let chips = window.spots(Role::CheckBox);
    window.click(chips[1]);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::FileProperties(
                FilePropertiesMessage::PermissionToggled(
                    FilePropertiesPermissionClass::Owner,
                    FilePropertiesPermissionAccess::Write
                )
            )]
        ),
        "{sent:?}"
    );
}

/// 选中的几个权限不一样，照样一项一项点着改。
#[test]
fn items_with_different_permissions_can_still_be_changed_together() {
    let mut window = open(several_with_different_permissions());
    assert!(window.find("Permissions are read-only").is_none());
    let chips = window.spots(Role::CheckBox);
    window.click(chips[4]);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::FileProperties(
                FilePropertiesMessage::PermissionToggled(
                    FilePropertiesPermissionClass::Group,
                    FilePropertiesPermissionAccess::Write
                )
            )]
        ),
        "{sent:?}"
    );
}

#[test]
fn while_permissions_are_saved_nothing_can_be_toggled_or_refreshed() {
    let mut properties = loaded(single(file_details(None), None));
    properties.permission_update = FilePropertiesPermissionUpdate::SavingCurrentItem {
        permissions: PermissionSpread::of(FilePropertiesPermissions::from_mode(0o600)),
    };
    let mut window = open(properties);
    for each in window.spots(Role::CheckBox) {
        window.click(each);
    }
    let refresh = window.words("Refresh");
    window.click(refresh);
    assert!(window.sent().is_empty());
}

#[test]
fn the_refresh_button_reads_everything_again() {
    let mut window = open(loaded(single(file_details(None), None)));
    let refresh = window.words("Refresh");
    window.click(refresh);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::FileProperties(
            FilePropertiesMessage::RefreshRequested
        )]
    ));
}

#[test]
fn editing_tags_asks_the_main_window_for_the_editor() {
    let mut window = open(loaded(single(file_details(None), None)));
    let edit = window.words("Edit...");
    window.click(edit);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::Tags(TagMessage::EditorRequested(paths))]
                if **paths == [PathBuf::from("/tmp/notes.txt")]
        ),
        "{sent:?}"
    );
}

#[test]
fn a_folder_changes_its_color_and_resets_its_style() {
    let mut window = open(folder());
    let blue = window.words("Blue");
    window.click(blue);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::FileProperties(
                FilePropertiesMessage::FolderStyleEdited(file_core::FolderStyleEdit::Color(Some(
                    TagColor::Blue
                )))
            )]
        ),
        "{sent:?}"
    );
    // 默认样式没有可重置的；「应用到里面的所有项目」只有文件夹有。
    let reset = window.words("Reset");
    window.click(reset);
    assert!(window.sent().is_empty());
    let apply = window.words("Apply");
    window.click(apply);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::FileProperties(
            FilePropertiesMessage::ApplyPermissionsToEnclosedItems
        )]
    ));
}

/// 图标把文件夹的样子整个换掉：写着用的哪个，颜色不能改，去掉它才行。
#[test]
fn a_folder_with_its_own_icon_sets_its_color_aside() {
    let mut state = folder();
    let FilePropertiesLoadState::Loaded(FilePropertiesPresentation::Single(single)) =
        &mut state.load_state
    else {
        unreachable!("读好的单个文件夹");
    };
    single.folder_style = Ok(FolderStyle {
        icon: Some(ChosenIcon::Themed("folder-games".into())),
        ..FolderStyle::default()
    });
    let mut window = open(state);
    assert!(window.find("folder-games").is_some());

    let blue = window.words("Blue");
    window.click(blue);
    assert!(window.sent().is_empty());

    let remove = window.words("Remove");
    window.click(remove);
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [Message::FileProperties(
                FilePropertiesMessage::FolderStyleEdited(file_core::FolderStyleEdit::Icon(None))
            )]
        ),
        "{sent:?}"
    );
}

#[test]
fn escape_and_the_refresh_key_go_to_the_main_window() {
    let mut window = open(loaded(single(file_details(None), None)));
    window.key(Key::Escape, None, Modifiers::default());
    window.key(Key::Function(5), None, Modifiers::default());
    let sent = window.sent();
    assert!(
        matches!(
            sent.as_slice(),
            [
                Message::SideWindowKey(SideWindow::Properties, escape),
                Message::SideWindowKey(SideWindow::Properties, refresh),
            ] if *escape == KeyPress::named(NamedKey::Escape)
                && *refresh == KeyPress::named(NamedKey::Function(5))
        ),
        "{sent:?}"
    );
}

#[test]
fn saving_permissions_is_gray_and_anything_that_failed_is_red() {
    let permissions = PermissionSpread::of(FilePropertiesPermissions::from_mode(0o644));
    assert!(permissions_status(&FilePropertiesPermissionUpdate::Idle).is_none());
    assert!(matches!(
        permissions_status(&FilePropertiesPermissionUpdate::SavingCurrentItem { permissions }),
        Some(Note::Hint(_))
    ));
    assert!(matches!(
        permissions_status(&FilePropertiesPermissionUpdate::BatchCompleted(
            PermissionBatchOutcome {
                succeeded_count: 2,
                failures: Vec::new(),
            }
        )),
        Some(Note::Hint(_))
    ));
    // 部分失败也是失败；一大批没改成的只列前几个。
    let mut batch = PermissionBatchOutcome::default();
    batch.record(Path::new("/tmp/a"), Ok(()));
    for _ in 0..1000 {
        batch.record(Path::new("/tmp/b"), Err("denied".to_owned()));
    }
    let Some(Note::Error(words)) =
        permissions_status(&FilePropertiesPermissionUpdate::BatchCompleted(batch))
    else {
        panic!("a partial failure is a failure");
    };
    assert_eq!(words.lines().count(), 7);
    assert!(matches!(
        permissions_status(&FilePropertiesPermissionUpdate::Failed("denied".to_owned())),
        Some(Note::Error(_))
    ));
}

#[test]
fn creation_time_is_left_out_when_the_file_system_has_none() {
    let labels = |created| {
        time_rows(&single(file_details(None), created))
            .into_iter()
            .map(|(label, _)| label)
            .collect::<Vec<_>>()
    };
    let created = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1));

    assert_eq!(
        labels(created),
        [
            tr!("Created"),
            tr!("Modified"),
            tr!("Accessed"),
            tr!("Status Changed")
        ]
    );
    assert_eq!(
        labels(None),
        [tr!("Modified"), tr!("Accessed"), tr!("Status Changed")]
    );
}

#[test]
fn contents_say_when_part_of_the_folder_could_not_be_read() {
    let complete = display_contents(&contents(0));
    let incomplete = display_contents(&contents(2));

    assert!(!complete.contains("unreadable") && !complete.contains("无法读取"));
    assert!(incomplete.starts_with(&complete));
    assert!(incomplete.contains("unreadable") || incomplete.contains("无法读取"));
}

#[test]
fn contents_count_items_and_leave_the_total_to_the_size_rows() {
    let contents = contents(0);
    assert!(!display_contents(&contents).contains(&format_file_size(contents.total_size_bytes)));
}

#[test]
fn files_show_the_type_name_and_type_others_show_their_kind() {
    assert_eq!(
        type_text(&file_details(Some("PNG image"))),
        "PNG image (image/png)"
    );
    assert_eq!(type_text(&file_details(None)), "image/png");
    assert_eq!(
        type_text(&FilePropertiesKindDetails::Symlink(Ok("/a".into()))),
        file_kind_label(FileKind::Symlink)
    );
}

#[test]
fn single_items_name_their_owner_and_group_multiple_items_do_not() {
    let owner = FilePropertiesOwner {
        user: "alice".to_owned(),
        group: "staff".to_owned(),
    };
    let note = |class, owner| permission_subject_note(class, owner);

    assert_eq!(
        note(FilePropertiesPermissionClass::Owner, Some(&owner)),
        "alice"
    );
    assert_eq!(
        note(FilePropertiesPermissionClass::Group, Some(&owner)),
        "staff"
    );
    assert_eq!(
        note(FilePropertiesPermissionClass::Others, Some(&owner)),
        tr!("Other users")
    );
    assert_eq!(
        note(FilePropertiesPermissionClass::Owner, None),
        tr!("Primary user")
    );
}

#[test]
fn the_default_application_row_says_what_is_known() {
    assert_eq!(
        default_application_text(&FilePropertiesLookup::Ready(Some("Viewer".to_owned()))),
        "Viewer"
    );
    assert_eq!(
        default_application_text(&FilePropertiesLookup::Ready(None)),
        tr!("No default application")
    );
    assert_eq!(
        default_application_text(&FilePropertiesLookup::Pending),
        tr!("Reading...")
    );
}

#[test]
fn an_empty_media_reading_hides_the_details_group() {
    assert!(media_details_group(&FilePropertiesLookup::Ready(Vec::new())).is_none());
    assert!(media_details_group(&FilePropertiesLookup::Pending).is_some());
}

#[test]
fn the_disk_bar_shows_the_used_share() {
    let volume = |total_bytes, available_bytes| VolumeUsage {
        mount_point: "/".into(),
        fs_type: "ext4".to_owned(),
        total_bytes,
        available_bytes,
    };
    assert_eq!(used_fraction(&volume(100, 40)), 0.6);
    assert_eq!(used_fraction(&volume(0, 0)), 0.0);
}
