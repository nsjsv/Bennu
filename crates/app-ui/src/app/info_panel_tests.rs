use std::collections::HashSet;
use std::path::PathBuf;

use super::*;
use crate::app::info_panel_rows::InfoValueRow;
use crate::config;
use crate::model::BrowserLocation;
use crate::view::InfoValue;

/// 停靠区显示着（默认布局里信息面板是当前标签），活动窗格在 /workspace。
fn browser() -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.right_dock.toggle_visible();
    browser
}

fn select(browser: &mut FileBrowser, paths: &[&str]) {
    let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    browser
        .tab_mut()
        .selected_paths
        .replace(paths.iter().cloned().collect::<HashSet<_>>());
    browser.tab_mut().selected = paths.last().cloned();
}

fn snapshot_of(path: &str) -> FilePropertiesSnapshot {
    FilePropertiesSnapshot {
        name: PathBuf::from(path).file_name().unwrap().to_owned(),
        location: PathBuf::from("/workspace"),
        created: None,
        modified: None,
        accessed: None,
        changed: None,
        size_bytes: 1,
        disk_size_bytes: 4096,
        details: crate::model::FilePropertiesKindDetails::Other,
        owner: crate::model::FilePropertiesOwner {
            user: "me".to_owned(),
            group: "me".to_owned(),
        },
        volume: Err("none".to_owned()),
        permissions: None,
        tags: Ok(Vec::new()),
        folder_style: Ok(file_core::FolderStyle::default()),
    }
}

#[test]
fn the_target_is_the_folder_one_item_or_the_selection() {
    let mut browser = browser();
    drop(browser.sync_info_panel());
    assert_eq!(
        browser.info_panel.target(),
        Some(&InfoTarget::Folder(PathBuf::from("/workspace")))
    );

    select(&mut browser, &["/workspace/a.txt"]);
    drop(browser.sync_info_panel());
    assert_eq!(
        browser.info_panel.target(),
        Some(&InfoTarget::Entry(PathBuf::from("/workspace/a.txt")))
    );

    let request = browser.info_panel.request;
    select(&mut browser, &["/workspace/a.txt", "/workspace/b.txt"]);
    drop(browser.sync_info_panel());
    assert_eq!(browser.info_panel.target(), Some(&InfoTarget::Selection));
    assert_eq!(
        browser.info_panel.request, request,
        "several selected read nothing"
    );
    assert!(browser.info_panel.facts().is_none());
}

#[test]
fn nothing_is_read_while_the_info_panel_is_not_showing() {
    let mut browser = browser();
    // 叠到预览那格后面：不是当前标签。
    browser
        .right_dock
        .move_panel(DockPanel::Info, crate::right_dock::DropTarget::Join(0));
    browser.right_dock.select(DockPanel::Preview);
    select(&mut browser, &["/workspace/a.txt"]);

    drop(browser.sync_info_panel());

    assert_eq!(browser.info_panel.request, 0);
    assert_eq!(browser.info_panel.target(), None);
}

#[test]
fn a_result_for_an_earlier_target_is_dropped() {
    let mut browser = browser();
    select(&mut browser, &["/workspace/a.txt"]);
    drop(browser.sync_info_panel());
    let first = browser.info_panel.request;
    select(&mut browser, &["/workspace/b.txt"]);
    drop(browser.sync_info_panel());

    drop(browser.handle_info_panel_message(InfoPanelMessage::Loaded {
        request: first,
        outcome: Ok(Box::new(snapshot_of("/workspace/a.txt"))),
    }));
    assert!(browser.info_panel.facts().unwrap().snapshot.is_none());

    drop(browser.handle_info_panel_message(InfoPanelMessage::Loaded {
        request: browser.info_panel.request,
        outcome: Ok(Box::new(snapshot_of("/workspace/b.txt"))),
    }));
    let facts = browser.info_panel.facts().unwrap();
    assert_eq!(facts.path, PathBuf::from("/workspace/b.txt"));
    assert!(facts.snapshot.is_some());
}

#[test]
fn a_toggled_field_is_kept_in_the_settings() {
    let mut browser = browser();
    assert!(browser.user_config.info_panel.shows(InfoField::Owner));
    drop(browser.handle_info_panel_message(InfoPanelMessage::FieldToggled(InfoField::Owner)));
    assert!(!browser.user_config.info_panel.shows(InfoField::Owner));
}

/// 选中 a.txt、快速读取到了：面板里有标题和各字段的行。
fn browser_showing_a_loaded_file() -> FileBrowser {
    let mut browser = browser();
    select(&mut browser, &["/workspace/a.txt"]);
    drop(browser.sync_info_panel());
    drop(browser.handle_info_panel_message(InfoPanelMessage::Loaded {
        request: browser.info_panel.request,
        outcome: Ok(Box::new(snapshot_of("/workspace/a.txt"))),
    }));
    drop(browser.sync_info_panel());
    browser
}

fn row_keyed_by<'a>(browser: &'a FileBrowser, label: &str) -> &'a InfoValueRow {
    browser
        .info_panel
        .rows()
        .values()
        .iter()
        .find(|row| row.label == label)
        .unwrap_or_else(|| panic!("no row labelled {label}"))
}

fn keys(browser: &FileBrowser) -> Vec<(String, u64)> {
    browser
        .info_panel
        .rows()
        .values()
        .iter()
        .map(|row| (row.label.clone(), row.key))
        .collect()
}

#[test]
fn rows_are_stored_when_the_facts_arrive() {
    let mut browser = browser();
    select(&mut browser, &["/workspace/a.txt"]);
    drop(browser.sync_info_panel());
    assert_eq!(browser.info_panel.rows().title(), Some("a.txt"));
    assert!(
        browser.info_panel.rows().values().is_empty(),
        "nothing is known before the read finishes"
    );

    let browser = browser_showing_a_loaded_file();
    let location = row_keyed_by(&browser, &tr!("Location"));
    assert_eq!(location.value, InfoValue::Text("/workspace".to_owned()));
    assert!(browser.info_panel.rows().values().len() > 1);
}

/// 换了条目，哪怕两个文件各行的文字一模一样，也不能沿用旧行：旧行里的焦点和选区属于上一个文件。
#[test]
fn a_new_target_gets_new_rows_even_when_the_text_is_the_same() {
    let mut browser = browser_showing_a_loaded_file();
    let before = keys(&browser);

    select(&mut browser, &["/workspace/b.txt"]);
    drop(browser.sync_info_panel());
    drop(browser.handle_info_panel_message(InfoPanelMessage::Loaded {
        request: browser.info_panel.request,
        outcome: Ok(Box::new(snapshot_of("/workspace/b.txt"))),
    }));
    drop(browser.sync_info_panel());

    let after = keys(&browser);
    assert_eq!(browser.info_panel.rows().title(), Some("b.txt"));
    assert_eq!(after.len(), before.len());
    assert!(after
        .iter()
        .zip(&before)
        .all(|((_, new_key), (_, old_key))| new_key != old_key));
}

#[test]
fn toggling_a_field_changes_the_rows_and_keeps_the_others() {
    let mut browser = browser_showing_a_loaded_file();
    let before = keys(&browser);
    assert!(before.iter().any(|(label, _)| *label == tr!("Owner")));

    drop(browser.handle_info_panel_message(InfoPanelMessage::FieldToggled(InfoField::Owner)));
    drop(browser.sync_info_panel());

    let after = keys(&browser);
    assert!(!after.iter().any(|(label, _)| *label == tr!("Owner")));
    let without_owner: Vec<_> = before
        .into_iter()
        .filter(|(label, _)| *label != tr!("Owner"))
        .collect();
    assert_eq!(after, without_owner);
}

#[test]
fn a_changed_folder_count_replaces_only_its_row() {
    let mut browser = browser();
    drop(browser.sync_info_panel());
    drop(browser.handle_info_panel_message(InfoPanelMessage::Loaded {
        request: browser.info_panel.request,
        outcome: Ok(Box::new(snapshot_of("/workspace"))),
    }));
    drop(browser.sync_info_panel());
    let before = keys(&browser);
    let items = row_keyed_by(&browser, &tr!("Items"));
    assert_eq!(items.value, InfoValue::Text("0".to_owned()));

    browser.tab_mut().entries = vec![file_entry("/workspace/a.txt")].into();
    drop(browser.sync_info_panel());

    assert_eq!(
        row_keyed_by(&browser, &tr!("Items")).value,
        InfoValue::Text("1".to_owned())
    );
    for ((label, old_key), (_, new_key)) in before.iter().zip(keys(&browser).iter()) {
        assert_eq!(
            label == &tr!("Items"),
            old_key != new_key,
            "only the changed row is replaced ({label})"
        );
    }
}

fn file_entry(path: &str) -> file_core::DirectoryEntry {
    file_core::DirectoryEntry::new(
        PathBuf::from(path),
        file_core::FileKind::File,
        file_core::EntryMetadata::default(),
        false,
    )
}
