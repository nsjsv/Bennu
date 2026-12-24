use std::path::{Path, PathBuf};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use super::*;
use crate::config;
use crate::model::SidebarLocation;

fn bookmark(path: &str) -> SidebarLocation {
    SidebarLocation {
        label: sidebar_bookmark_label(Path::new(path)),
        path: PathBuf::from(path),
        kind: SidebarLocationKind::Bookmark,
    }
}

fn directory_entry(path: &Path) -> DirectoryEntry {
    DirectoryEntry::new(
        path.to_path_buf(),
        FileKind::Directory,
        EntryMetadata {
            len: 0,
            modified: None,
            ..EntryMetadata::default()
        },
        false,
    )
}

fn browser_with_bookmarks(bookmarks: Vec<SidebarLocation>) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.sidebar_locations = bookmarks;
    browser.tab_mut().directory_collection_phase = crate::model::DirectoryCollectionPhase::Ready;
    browser
}

#[test]
fn dropped_directory_inserts_bookmark_at_slot_index() {
    let mut browser = browser_with_bookmarks(vec![
        bookmark("/home/user/alpha"),
        bookmark("/home/user/beta"),
    ]);
    let source = PathBuf::from("/home/user/projects");
    browser.tab_mut().entries = vec![directory_entry(&source)].into();

    drop(
        browser
            .insert_sidebar_bookmark(SidebarBookmarkDropSlot::Insert { index: 1 }, source.clone()),
    );

    let favorites = browser.sidebar_favorite_locations();
    assert_eq!(favorites[0].path, PathBuf::from("/home/user/alpha"));
    assert_eq!(favorites[1].path, source);
    assert_eq!(favorites[2].path, PathBuf::from("/home/user/beta"));
}

#[test]
fn duplicate_bookmark_is_not_inserted_again() {
    let existing = PathBuf::from("/home/user/alpha");
    let mut browser = browser_with_bookmarks(vec![bookmark("/home/user/alpha")]);
    browser.tab_mut().entries = vec![directory_entry(&existing)].into();

    drop(browser.insert_sidebar_bookmark(SidebarBookmarkDropSlot::Insert { index: 0 }, existing));

    assert_eq!(browser.sidebar_favorite_locations().len(), 1);
}

#[test]
fn add_to_favorites_from_the_menu_appends_the_folder() {
    let mut browser = browser_with_bookmarks(vec![
        bookmark("/home/user/alpha"),
        bookmark("/home/user/beta"),
    ]);
    let source = PathBuf::from("/home/user/projects");

    drop(browser.add_sidebar_bookmark(source.clone()));

    let favorites = browser.sidebar_favorite_locations();
    assert_eq!(favorites.len(), 3);
    assert_eq!(favorites[2].path, source);
    assert_eq!(
        browser.user_config.sidebar_favorites.as_ref().map(Vec::len),
        Some(3)
    );
}

