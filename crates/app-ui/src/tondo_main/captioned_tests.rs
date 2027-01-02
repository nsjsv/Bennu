use std::path::Path;
use std::time::UNIX_EPOCH;

use file_core::{DirectoryEntry, DirectoryMetadataAvailability, EntryMetadata, FileKind};
use tondo_ui::MAIN_WINDOW;

use super::*;
use crate::model::BrowserViewMode;
use crate::tondo_main::test_window::Window;

fn entry(name: &str, kind: FileKind, metadata: EntryMetadata) -> DirectoryEntry {
    DirectoryEntry::new(Path::new("/files").join(name), kind, metadata, false)
}

fn read(bytes: u64) -> EntryMetadata {
    EntryMetadata {
        len: bytes,
        modified: Some(UNIX_EPOCH),
        filesystem_availability: DirectoryMetadataAvailability::Complete,
        ..EntryMetadata::default()
    }
}

fn unread() -> EntryMetadata {
    EntryMetadata {
        filesystem_availability: DirectoryMetadataAvailability::Pending,
        ..EntryMetadata::default()
    }
}

/// 名字下面写是什么、多大、什么时候改的；还没读到的先不写，文件夹没有大小。
#[test]
fn the_line_below_a_name_says_only_what_is_known() {
    let window = Window::showing(BrowserViewMode::Content, Vec::new());
    let line = |entry: &DirectoryEntry| {
        let columns = [ListColumnKind::Size, ListColumnKind::Modified];
        facts(
            window.browser(),
            entry,
            Some(entry_kind_label(entry)),
            &columns,
        )
    };
    assert_eq!(
        line(&entry("a.png", FileKind::File, unread())),
        tr!("%1 Image", "PNG")
    );
    let photo = line(&entry("a.png", FileKind::File, read(2048)));
    assert!(photo.starts_with("PNG Image · 2"), "{photo}");
    assert_eq!(photo.matches(" · ").count(), 2);
    let folder = line(&entry("folder", FileKind::Directory, read(4096)));
    assert_eq!(folder.matches(" · ").count(), 1, "文件夹不写大小：{folder}");
    let plain = entry("report.2026", FileKind::File, unread());
    assert_eq!(line(&plain), tr!("File"), "不认得的后缀不当类型写");
}

/// 东西少，换一种看法还是看得见那几项：也再报一次，要的缩略图、大小和时间不一样了。
#[test]
fn another_look_at_the_same_few_items_is_reported_again() {
    let few = ["a", "b"].map(|name| entry(name, FileKind::File, EntryMetadata::default()));
    for to in [
        BrowserViewMode::Icons,
        BrowserViewMode::Tiles,
        BrowserViewMode::Content,
    ] {
        let mut window = Window::showing(BrowserViewMode::List, few.to_vec());
        let pane = window.browser().active_pane_id();
        window.change(move |shell| shell.browser.tab_mut().choose_view_mode(to));
        let shown = window.browser().grid_items_shown(pane).expect("报过了");
        assert_eq!(shown.iter().cloned().flatten().count(), 2, "{to:?}");
    }
}

/// 平铺一行排几个，内容一行一个。
#[test]
fn tiles_sit_side_by_side_and_content_takes_the_whole_width() {
    let few = ["a", "b"].map(|name| entry(name, FileKind::File, EntryMetadata::default()));
    let names = |view_mode| {
        let window = Window::showing(view_mode, few.to_vec());
        window
            .runtime
            .bounds_of::<tondo_ui::InPlace<MainShell>>(MAIN_WINDOW)
    };
    let tiles = names(BrowserViewMode::Tiles);
    assert_eq!(tiles[0].y, tiles[1].y);
    let content = names(BrowserViewMode::Content);
    assert_eq!(content[0].x, content[1].x);
    assert!(content[1].y > content[0].bottom());
}
