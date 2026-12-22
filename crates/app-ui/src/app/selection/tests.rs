use std::path::PathBuf;

use crate::model::BrowserLocation;
use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use crate::{app::FileBrowser, config};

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
