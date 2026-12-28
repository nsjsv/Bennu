use super::context_menu_items::*;
use super::context_menu_layout::*;
use bennu_theme::icons::IconSymbol;

use super::*;

const EVERYTHING_AVAILABLE: SelectionMenuAvailability = SelectionMenuAvailability {
    can_batch_rename: true,
    can_create_symlink: true,
    can_convert: true,
    can_open_as_administrator: true,
    can_browse_archive: true,
    can_edit_launcher: true,
    can_edit_article: true,
    can_run: true,
};

#[test]
fn defaults_match_existing_menu_structure() {
    let preferences = ContextMenuPreferences::defaults();
    // 一级结构:组锚点折叠成员,其余保持全集原序;工具组插在移动和粘贴之间。
    assert_eq!(
        preferences.file_entry_menu_entries(
            FileMenuPlace::Folder,
            FileMenuTargetKind::File,
            EVERYTHING_AVAILABLE
        ),
        vec![
            FileEntryMenuEntry::Item(FileAreaMenuItem::Open),
            FileEntryMenuEntry::Item(FileAreaMenuItem::Run),
            FileEntryMenuEntry::Group {
                anchor: FileAreaMenuItem::SmartExtractHere,
                members: vec![
                    FileAreaMenuItem::ExtractToArchiveFolder,
                    FileAreaMenuItem::ExtractTo,
                    FileAreaMenuItem::CheckArchive,
                    FileAreaMenuItem::BrowseArchive,
                ],
            },
            FileEntryMenuEntry::Item(FileAreaMenuItem::OpenWith),
            FileEntryMenuEntry::Item(FileAreaMenuItem::OpenAsAdministrator),
            FileEntryMenuEntry::Group {
                anchor: FileAreaMenuItem::Copy,
                members: vec![FileAreaMenuItem::Duplicate, FileAreaMenuItem::CopyPath],
            },
            FileEntryMenuEntry::Item(FileAreaMenuItem::Move),
            FileEntryMenuEntry::Group {
                anchor: FileAreaMenuItem::Tools,
                members: vec![
                    FileAreaMenuItem::CreateArchive,
                    FileAreaMenuItem::ConvertFormat,
                    FileAreaMenuItem::FileChecksum,
                    FileAreaMenuItem::EditLauncher,
                    FileAreaMenuItem::EditArticle,
                    FileAreaMenuItem::CreateSymlink,
                ],
            },
            FileEntryMenuEntry::Item(FileAreaMenuItem::Paste),
            FileEntryMenuEntry::Group {
                anchor: FileAreaMenuItem::Rename,
                members: vec![FileAreaMenuItem::BatchRename],
            },
            FileEntryMenuEntry::Group {
                anchor: FileAreaMenuItem::NewEntry,
                members: vec![
                    FileAreaMenuItem::NewFile,
                    FileAreaMenuItem::NewFolder,
                    FileAreaMenuItem::NewFolderFromSelection,
                ],
            },
            FileEntryMenuEntry::Item(FileAreaMenuItem::OpenTerminalHere),
            FileEntryMenuEntry::Item(FileAreaMenuItem::SendToPhone),
            FileEntryMenuEntry::Item(FileAreaMenuItem::Actions),
            FileEntryMenuEntry::Item(FileAreaMenuItem::Delete),
            FileEntryMenuEntry::Item(FileAreaMenuItem::Tags),
            FileEntryMenuEntry::Item(FileAreaMenuItem::Properties),
        ]
    );
}

/// 老用户存的布局里没有"动作"这一项：它落在"发到手机"后面，不跑到菜单最后。
#[test]
fn the_new_actions_slot_lands_next_to_its_neighbor_in_an_old_layout() {
    let stored: Vec<(String, bool)> = FILE_ENTRY_MENU_ITEMS
        .iter()
        .filter(|item| **item != FileAreaMenuItem::Actions)
        .map(|item| (item.config_value().to_owned(), true))
        .collect();
    let layout = ContextMenuLayout::<FileAreaMenuItem>::normalized_from_stored(
        &stored,
        &FILE_ENTRY_MENU_ITEMS,
        FileAreaMenuItem::from_config_value,
    );
    let items = layout
        .entries
        .iter()
        .map(|entry| entry.item)
        .collect::<Vec<_>>();
    let actions = items
        .iter()
        .position(|item| *item == FileAreaMenuItem::Actions)
        .unwrap();
    assert_eq!(items[actions - 1], FileAreaMenuItem::SendToPhone);
    assert_eq!(items[actions + 1], FileAreaMenuItem::Delete);
}

#[test]
fn runtime_eligibility_gates_members_and_degrades_groups() {
    let preferences = ContextMenuPreferences::defaults();
    // 目录:工具子菜单无文件校验。
    let tools_members = |target_kind: FileMenuTargetKind, can_create_symlink: bool| {
        preferences
            .file_entry_menu_entries(
                FileMenuPlace::Folder,
                target_kind,
                SelectionMenuAvailability {
                    can_create_symlink,
                    ..EVERYTHING_AVAILABLE
                },
            )
            .iter()
            .find_map(|entry| match entry {
                FileEntryMenuEntry::Group {
                    anchor: FileAreaMenuItem::Tools,
                    members,
                } => Some(members.clone()),
                _ => None,
            })
            .unwrap()
    };
    assert!(
        !tools_members(FileMenuTargetKind::Folder, true).contains(&FileAreaMenuItem::FileChecksum)
    );
    // 远程挂载:工具子菜单无创建符号链接。
    assert!(
        !tools_members(FileMenuTargetKind::File, false).contains(&FileAreaMenuItem::CreateSymlink)
    );
    // 选的不是能跑的程序、脚本:没有「运行」。
    let not_runnable = preferences.file_entry_menu_entries(
        FileMenuPlace::Folder,
        FileMenuTargetKind::File,
        SelectionMenuAvailability {
            can_run: false,
            ..EVERYTHING_AVAILABLE
        },
    );
    assert!(!not_runnable.contains(&FileEntryMenuEntry::Item(FileAreaMenuItem::Run)));
    // 不可批量重命名:重命名组退化为普通行。
    let entries = preferences.file_entry_menu_entries(
        FileMenuPlace::Folder,
        FileMenuTargetKind::File,
        SelectionMenuAvailability {
            can_batch_rename: false,
            ..EVERYTHING_AVAILABLE
        },
    );
    assert!(entries.contains(&FileEntryMenuEntry::Item(FileAreaMenuItem::Rename)));
    assert!(!entries.iter().any(|entry| matches!(
        entry,
        FileEntryMenuEntry::Group {
            anchor: FileAreaMenuItem::Rename,
            ..
        }
    )));
}

/// 转换格式只看选中集合有没有对话框收的文件，不看菜单打在哪、打在什么目标上。
#[test]
fn convert_format_follows_the_selection_not_the_place_or_target() {
    let preferences = ContextMenuPreferences::defaults();
    let offered = |place, target_kind, can_convert| {
        preferences
            .file_entry_menu_entries(
                place,
                target_kind,
                SelectionMenuAvailability {
                    can_convert,
                    ..EVERYTHING_AVAILABLE
                },
            )
            .iter()
            .any(|entry| match entry {
                FileEntryMenuEntry::Group { members, .. } => {
                    members.contains(&FileAreaMenuItem::ConvertFormat)
                }
                FileEntryMenuEntry::Item(item) => *item == FileAreaMenuItem::ConvertFormat,
            })
    };
    for place in [FileMenuPlace::Folder, FileMenuPlace::SearchResults] {
        for target_kind in [FileMenuTargetKind::File, FileMenuTargetKind::Folder] {
            assert!(
                offered(place, target_kind, true),
                "{place:?} {target_kind:?}"
            );
            assert!(
                !offered(place, target_kind, false),
                "{place:?} {target_kind:?}"
            );
        }
    }
}

#[test]
fn selection_only_items_stay_out_of_the_blank_area_menu() {
    // 复制副本 / 收纳文件夹 / 复制路径 / 创建符号链接都作用于选中条目,
    // 空白处右键没有选中项,不提供这些条目。
    for item in FILE_BLANK_MENU_ITEMS {
        assert!(!matches!(
            item,
            FileAreaMenuItem::Duplicate
                | FileAreaMenuItem::NewFolderFromSelection
                | FileAreaMenuItem::CopyPath
                | FileAreaMenuItem::CreateSymlink
        ));
    }
}

#[test]
fn new_entry_position_tracks_visibility() {
    let mut preferences = ContextMenuPreferences::defaults();
    // 隐藏前 9 项(Open/运行/打开所在文件夹/两个解压项/OpenWith/加入收藏夹/以管理员身份打开/Copy);
    // 组行随锚点一起消失。下标 0..12：打开、运行、解压一组、打开方式、收藏、管理员打开、复制。
    for index in 0..12 {
        preferences.file_entry.toggle(index);
    }
    let entries = preferences.file_entry_menu_entries(
        FileMenuPlace::Folder,
        FileMenuTargetKind::File,
        SelectionMenuAvailability {
            can_batch_rename: false,
            ..EVERYTHING_AVAILABLE
        },
    );
    let new_entry_index = entries
        .iter()
        .position(|entry| {
            matches!(
                entry,
                FileEntryMenuEntry::Group {
                    anchor: FileAreaMenuItem::NewEntry,
                    ..
                }
            )
        })
        .unwrap();
    // 前面剩移动、工具组、粘贴、重命名共 4 行。
    assert_eq!(new_entry_index, 4);
}

#[test]
fn hidden_group_anchor_hides_the_whole_group() {
    let mut preferences = ContextMenuPreferences::defaults();
    let copy_index = preferences
        .file_entry
        .entries
        .iter()
        .position(|entry| entry.item == FileAreaMenuItem::Copy)
        .unwrap();
    preferences.file_entry.toggle(copy_index);
    let entries = preferences.file_entry_menu_entries(
        FileMenuPlace::Folder,
        FileMenuTargetKind::File,
        EVERYTHING_AVAILABLE,
    );
    assert!(!entries.iter().any(|entry| matches!(
        entry,
        FileEntryMenuEntry::Group {
            anchor: FileAreaMenuItem::Copy,
            ..
        }
    )));
    // 成员也不作为一级行出现。
    assert!(!entries.iter().any(|entry| matches!(
        entry,
        FileEntryMenuEntry::Item(FileAreaMenuItem::Duplicate)
            | FileEntryMenuEntry::Item(FileAreaMenuItem::CopyPath)
    )));
}

#[test]
fn empty_member_lists_degrade_or_omit_group_rows() {
    let mut preferences = ContextMenuPreferences::defaults();
    let toggle_item = |preferences: &mut ContextMenuPreferences, member: FileAreaMenuItem| {
        let index = preferences
            .file_entry
            .entries
            .iter()
            .position(|entry| entry.item == member)
            .unwrap();
        preferences.file_entry.toggle(index);
    };
    // 复制组成员全部隐藏 → 复制退化为普通行(单点动作仍在)。
    toggle_item(&mut preferences, FileAreaMenuItem::Duplicate);
    toggle_item(&mut preferences, FileAreaMenuItem::CopyPath);
    let entries = preferences.file_entry_menu_entries(
        FileMenuPlace::Folder,
        FileMenuTargetKind::File,
        EVERYTHING_AVAILABLE,
    );
    assert!(entries.contains(&FileEntryMenuEntry::Item(FileAreaMenuItem::Copy)));
    // 工具组成员全部隐藏 → 纯触发器整行省略。
    for member in [
        FileAreaMenuItem::CreateArchive,
        FileAreaMenuItem::ConvertFormat,
        FileAreaMenuItem::FileChecksum,
        FileAreaMenuItem::CreateSymlink,
        FileAreaMenuItem::EditLauncher,
        FileAreaMenuItem::EditArticle,
    ] {
        toggle_item(&mut preferences, member);
    }
    let entries = preferences.file_entry_menu_entries(
        FileMenuPlace::Folder,
        FileMenuTargetKind::File,
        EVERYTHING_AVAILABLE,
    );
    assert!(!entries.iter().any(|entry| matches!(
        entry,
        FileEntryMenuEntry::Group {
            anchor: FileAreaMenuItem::Tools,
            ..
        }
    )));
    // 「新建...」也只会展开：成员全部隐藏就整行省略。
    for member in [
        FileAreaMenuItem::NewFile,
        FileAreaMenuItem::NewFolder,
        FileAreaMenuItem::NewFolderFromSelection,
    ] {
        toggle_item(&mut preferences, member);
    }
    let entries = preferences.file_entry_menu_entries(
        FileMenuPlace::Folder,
        FileMenuTargetKind::File,
        EVERYTHING_AVAILABLE,
    );
    assert!(!entries.iter().any(|entry| matches!(
        entry,
        FileEntryMenuEntry::Group {
            anchor: FileAreaMenuItem::NewEntry,
            ..
        }
    )));
}

#[test]
fn all_hidden_menus_report_empty() {
    let mut preferences = ContextMenuPreferences::defaults();
    let count = preferences.trash.entries.len();
    for index in 0..count {
        preferences.trash.toggle(index);
    }
    assert!(preferences.trash_items(true).is_empty());
}

#[test]
fn normalized_from_stored_restores_missing_and_drops_unknown() {
    let stored = vec![
        ("copy".to_owned(), true),
        ("bogus".to_owned(), false),
        ("open".to_owned(), false),
        ("copy".to_owned(), false),
    ];
    let layout = ContextMenuLayout::<FileAreaMenuItem>::normalized_from_stored(
        &stored,
        &FILE_ENTRY_MENU_ITEMS,
        FileAreaMenuItem::from_config_value,
    );
    assert_eq!(layout.entries[0].item, FileAreaMenuItem::Copy);
    assert!(layout.entries[0].visible);
    let open = layout
        .entries
        .iter()
        .position(|entry| entry.item == FileAreaMenuItem::Open)
        .unwrap();
    assert!(!layout.entries[open].visible);
    // 缺失项补回且可见，紧跟默认顺序里它前面的那项；总数等于全集。
    assert_eq!(layout.entries.len(), FILE_ENTRY_MENU_ITEMS.len());
    assert_eq!(layout.entries[open + 1].item, FileAreaMenuItem::Run);
    assert_eq!(layout.entries[1].item, FileAreaMenuItem::Duplicate);
    assert!(layout
        .entries
        .iter()
        .filter(|entry| entry.item != FileAreaMenuItem::Open)
        .all(|entry| entry.visible));
}

#[test]
fn stored_layout_missing_new_items_puts_them_back_where_they_belong() {
    // 老配置没有后来加的项:各自插回默认顺序里前一项的后面且可见,其余保持存储顺序。
    let old_items = [
        FileAreaMenuItem::Open,
        FileAreaMenuItem::OpenWith,
        FileAreaMenuItem::Copy,
        FileAreaMenuItem::Duplicate,
        FileAreaMenuItem::Move,
        FileAreaMenuItem::CreateArchive,
        FileAreaMenuItem::ConvertFormat,
        FileAreaMenuItem::FileChecksum,
        FileAreaMenuItem::Paste,
        FileAreaMenuItem::Rename,
        FileAreaMenuItem::BatchRename,
        FileAreaMenuItem::NewEntry,
        FileAreaMenuItem::NewFolderFromSelection,
        FileAreaMenuItem::OpenTerminalHere,
        FileAreaMenuItem::CopyPath,
        FileAreaMenuItem::CreateSymlink,
        FileAreaMenuItem::Delete,
        FileAreaMenuItem::Properties,
    ];
    let stored: Vec<(String, bool)> = old_items
        .iter()
        .map(|item| (item.config_value().to_owned(), true))
        .collect();
    let layout = ContextMenuLayout::<FileAreaMenuItem>::normalized_from_stored(
        &stored,
        &FILE_ENTRY_MENU_ITEMS,
        FileAreaMenuItem::from_config_value,
    );
    let items = layout
        .entries
        .iter()
        .map(|entry| entry.item)
        .collect::<Vec<_>>();
    assert_eq!(items, FILE_ENTRY_MENU_ITEMS);
    assert!(layout.entries.iter().all(|entry| entry.visible));
}

#[test]
fn file_entry_settings_rows_project_groups_to_single_rows() {
    let preferences = ContextMenuPreferences::defaults();
    let rows = preferences.settings_rows(ContextMenuSettingsPage::FileEntry);
    // 35 项中 16 个成员收在组里,顶级行 = 19 行。
    assert_eq!(rows.len(), 19);
    let group_anchors: Vec<_> = rows.iter().filter_map(|row| row.group_anchor).collect();
    assert_eq!(
        group_anchors,
        vec![
            FileAreaMenuItem::SmartExtractHere,
            FileAreaMenuItem::Copy,
            FileAreaMenuItem::Tools,
            FileAreaMenuItem::Rename,
            FileAreaMenuItem::NewEntry,
        ]
    );
    // entry_index 指向布局真实下标：解压一组的 4 个成员占了下标 4..8。
    assert_eq!(rows[0].entry_index, 0);
    assert_eq!(rows[4].entry_index, 8);
    // 成员面板行带布局下标,按成员表顺序。
    let members = preferences
        .settings_member_rows(ContextMenuSettingsPage::FileEntry, FileAreaMenuItem::Tools);
    assert_eq!(members.len(), 6);
    assert_eq!(members[0].label, "Create Archive...");
    assert_eq!(members[5].label, "Create Symbolic Link");
}

#[test]
fn file_entry_drag_moves_the_anchor_entry_only() {
    let mut preferences = ContextMenuPreferences::defaults();
    // 复制组锚点是第 7 行;拖到第 14 行(发送到手机)：锚点条目换位,成员条目留在原下标。
    let rows = preferences.settings_rows(ContextMenuSettingsPage::FileEntry);
    preferences.reorder_settings_row(
        ContextMenuSettingsPage::FileEntry,
        rows[7].entry_index,
        rows[14].entry_index,
    );
    let rows = preferences.settings_rows(ContextMenuSettingsPage::FileEntry);
    assert_eq!(rows[14].label, "Copy");
    // 锚点移走后,原下标 11 由成员 Duplicate 顶上;CopyPath 前移到 27。
    assert_eq!(
        preferences.file_entry.entries[11].item,
        FileAreaMenuItem::Duplicate
    );
    assert_eq!(
        preferences.file_entry.entries[27].item,
        FileAreaMenuItem::CopyPath
    );
}

#[test]
fn list_columns_keep_name_visible() {
    let mut preferences = ContextMenuPreferences::defaults();
    let name_index = preferences
        .list_columns
        .entries
        .iter()
        .position(|entry| entry.item == ListColumnKind::Name)
        .unwrap();
    preferences.toggle_settings_row(ContextMenuSettingsPage::ListColumns, name_index);
    assert!(preferences
        .list_column_items()
        .contains(&ListColumnKind::Name));
    assert_eq!(
        preferences.settings_rows(ContextMenuSettingsPage::ListColumns)[name_index],
        ContextMenuSettingsRow {
            label: "Name".to_owned(),
            icon: IconSymbol::List,
            visible: true,
            locked: true,
            entry_index: name_index,
            group_anchor: None,
            button: None,
        }
    );
}

#[test]
fn reorder_settings_row_moves_and_clamps() {
    let mut preferences = ContextMenuPreferences::defaults();
    preferences.reorder_settings_row(ContextMenuSettingsPage::Trash, 1, 0);
    assert_eq!(
        preferences.trash.entries[0].item,
        TrashMenuItem::DeletePermanently
    );
    // 同位移动与越界目标都是空操作。
    preferences.reorder_settings_row(ContextMenuSettingsPage::Trash, 0, 0);
    preferences.reorder_settings_row(
        ContextMenuSettingsPage::Trash,
        0,
        preferences.trash.entries.len(),
    );
    assert_eq!(
        preferences.trash.entries[0].item,
        TrashMenuItem::DeletePermanently
    );
}

#[test]
fn config_values_round_trip() {
    let mut preferences = ContextMenuPreferences::defaults();
    preferences.trash.toggle(0);
    preferences.reorder_settings_row(ContextMenuSettingsPage::Trash, 1, 0);
    let restored = ContextMenuPreferences::from_config_values(&preferences.to_config_values());
    assert_eq!(preferences, restored);
}

#[test]
fn saved_type_layout_from_the_old_more_menu_keeps_choices_and_gains_every_type() {
    let values = ContextMenuLayoutConfigValues {
        search_entry_types: vec![
            ("files".to_owned(), true),
            ("archives".to_owned(), false),
            ("links".to_owned(), true),
        ],
        ..ContextMenuLayoutConfigValues::default()
    };

    let preferences = ContextMenuPreferences::from_config_values(&values);

    assert_eq!(
        preferences.search_entry_type_items(),
        vec![
            SearchEntryTypePreset::Spreadsheets,
            SearchEntryTypePreset::Video,
            SearchEntryTypePreset::Images,
            SearchEntryTypePreset::Text,
            SearchEntryTypePreset::Documents,
            SearchEntryTypePreset::Folders,
            SearchEntryTypePreset::Audio,
            SearchEntryTypePreset::Pdf,
            SearchEntryTypePreset::Files,
            SearchEntryTypePreset::Links,
        ]
    );
}

/// 「加入收藏夹」只给还没收藏的文件夹，排在「打开方式」后面。
#[test]
fn add_to_favorites_is_offered_only_for_folders_not_yet_in_favorites() {
    let preferences = ContextMenuPreferences::defaults();
    let top_level_items = |target_kind| {
        preferences
            .file_entry_menu_entries(FileMenuPlace::Folder, target_kind, EVERYTHING_AVAILABLE)
            .into_iter()
            .map(|entry| match entry {
                FileEntryMenuEntry::Item(item) => item,
                FileEntryMenuEntry::Group { anchor, .. } => anchor,
            })
            .collect::<Vec<_>>()
    };

    let folder_items = top_level_items(FileMenuTargetKind::Folder);
    let open_with = folder_items
        .iter()
        .position(|item| *item == FileAreaMenuItem::OpenWith)
        .expect("folders get Open With");
    assert_eq!(
        folder_items.get(open_with + 1),
        Some(&FileAreaMenuItem::AddToFavorites)
    );
    for target_kind in [FileMenuTargetKind::FavoriteFolder, FileMenuTargetKind::File] {
        assert!(!top_level_items(target_kind).contains(&FileAreaMenuItem::AddToFavorites));
    }
}

/// 放几个都行、不重复：新来的插在落下的那一格，后面的往后让；已经在上面的只是挪地方。
#[test]
fn a_button_goes_in_where_it_lands_and_the_rest_make_room() {
    use FileAreaMenuItem::{Copy, Delete, Move, Paste, Rename};
    let four = MenuButtons::for_entries();
    assert_eq!(four.items(), [Move, Copy, Paste, Rename]);

    let five = four.with(Delete, 1);
    assert_eq!(five.items(), [Move, Delete, Copy, Paste, Rename]);
    assert_eq!(
        five.with(Move, 2).items(),
        [Delete, Copy, Move, Paste, Rename]
    );
    assert_eq!(five.with(Delete, 99).items().last(), Some(&Delete));
}

/// 有横按钮以前存的配置用默认的；存过的（清空了的也算）照存的，放不上来的、重复的不要。
#[test]
fn stored_buttons_come_back_and_settings_from_before_them_get_the_defaults() {
    let defaults = ContextMenuPreferences::defaults();
    let mut values = defaults.to_config_values();
    values.buttons = None;
    assert_eq!(
        ContextMenuPreferences::from_config_values(&values),
        defaults
    );

    let mut preferences = defaults;
    preferences.set_buttons(
        ContextMenuSettingsPage::FileBlank,
        MenuButtons::from_config_values(&[]),
    );
    preferences.button_names = false;
    let restored = ContextMenuPreferences::from_config_values(&preferences.to_config_values());
    assert_eq!(restored, preferences);

    let ids = [
        "tools", "copy", "bogus", "copy", "delete", "open", "paste", "rename",
    ];
    let buttons = MenuButtons::from_config_values(&ids.map(str::to_owned));
    assert_eq!(
        buttons.items(),
        [
            FileAreaMenuItem::Copy,
            FileAreaMenuItem::Delete,
            FileAreaMenuItem::Open,
            FileAreaMenuItem::Paste,
            FileAreaMenuItem::Rename
        ]
    );
}
