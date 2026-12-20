use std::path::PathBuf;

use crate::model::BrowserLocation;
use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use crate::{
    app::FileBrowser,
    config,
    model::FileDropTarget as FileDragTarget,
};

fn test_entry(path: PathBuf, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(
        path,
        kind,
        EntryMetadata {
            len: 0,
            modified: None,
            ..EntryMetadata::default()
        },
        false,
    )
}

#[test]
fn drag_target_falls_back_from_source_parent_to_pane_directory() {
    let source = PathBuf::from("/right/file.txt");
    let source_parent = PathBuf::from("/right");
    let fallback = PathBuf::from("/left");

    let target = super::resolve_file_drag_target(
        &[source],
        None,
        Some(FileDragTarget::Directory(source_parent)),
        Some(fallback.clone()),
    );

    assert!(matches!(target, Some(FileDragTarget::Directory(path)) if path == fallback));
}

#[test]
fn drag_target_keeps_hovered_directory_in_target_pane() {
    let source = PathBuf::from("/right/file.txt");
    let hovered = PathBuf::from("/left/folder");
    let fallback = PathBuf::from("/left");

    let target = super::resolve_file_drag_target(
        &[source],
        None,
        Some(FileDragTarget::Directory(hovered.clone())),
        Some(fallback),
    );

    assert!(matches!(target, Some(FileDragTarget::Directory(path)) if path == hovered));
}

#[test]
fn drag_target_prefers_release_column_over_stale_hover_target() {
    let source = PathBuf::from("/right/file.txt");
    let stale_hover_target = PathBuf::from("/right");
    let release_column = PathBuf::from("/left/actual-column");
    let fallback = PathBuf::from("/left");

    let target = super::resolve_file_drag_target(
        &[source],
        Some(release_column.clone()),
        Some(FileDragTarget::Directory(stale_hover_target)),
        Some(fallback),
    );

    assert!(matches!(target, Some(FileDragTarget::Directory(path)) if path == release_column));
}

#[test]
fn drag_target_uses_pane_directory_when_hover_target_missing() {
    let source = PathBuf::from("/right/file.txt");
    let fallback = PathBuf::from("/left");

    let target = super::resolve_file_drag_target(&[source], None, None, Some(fallback.clone()));

    assert!(matches!(target, Some(FileDragTarget::Directory(path)) if path == fallback));
}

/// 渲染行用 `DirectoryEntry::expands_as_directory`，事件入口只有路径时用
/// `entry_acts_as_directory`：两种入口必须同口径。指向文件夹的链接当文件夹，打开时进链接自己的路径。
#[test]
fn path_lookup_and_entry_rule_agree_on_directories_archives_and_links() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/tmp"));
    let link = |name: &str, link_target| {
        DirectoryEntry::new(
            PathBuf::from("/tmp").join(name),
            FileKind::Symlink,
            EntryMetadata {
                link_target,
                ..EntryMetadata::default()
            },
            false,
        )
    };
    let entries = vec![
        test_entry(PathBuf::from("/tmp/photos"), FileKind::Directory),
        test_entry(PathBuf::from("/tmp/photos.7z"), FileKind::File),
        test_entry(PathBuf::from("/tmp/notes.txt"), FileKind::File),
        link("linked", Some(file_core::LinkTarget::Directory)),
        link("not-yet-followed", None),
    ];
    browser.tab_mut().entries = entries.clone().into();

    for entry in &entries {
        assert_eq!(
            browser.entry_acts_as_directory(entry.path()),
            entry.expands_as_directory(),
            "{:?}",
            entry.path()
        );
    }
    assert!(entries[1].expands_as_directory());
    assert!(!entries[2].expands_as_directory());
    assert!(entries[3].expands_as_directory());
    assert!(!entries[4].expands_as_directory());

    drop(browser.activate_path(entries[3].path().to_path_buf()));
    assert_eq!(browser.tab().current_directory(), Some(entries[3].path()));
}
