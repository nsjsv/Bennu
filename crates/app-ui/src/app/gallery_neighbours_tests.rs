use std::path::{Path, PathBuf};

use bennu_preview::original_image_preview::OriginalImagePreview;
use bennu_preview::picture::Picture;
use file_core::{DirectoryEntry, EntryMetadata, FileKind, ResolvedEntryChange};

use super::Photo;
use crate::app::FileBrowser;
use crate::config::default_user_config;
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserViewMode, ImagePreviewContent, ListSelection, Message,
    PreviewContent, PreviewState,
};

const PANE: BrowserPaneId = BrowserPaneId::PRIMARY;

/// 画廊里依次是这几样，看着第一样。
fn gallery_of(names: &[&str]) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    let entries = names.iter().map(|name| {
        let path = Path::new("/workspace").join(name);
        DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
    });
    browser.tab_mut().entries = entries.collect();
    drop(browser.select_browser_view_mode(PANE, BrowserViewMode::Gallery));
    turn_to(&mut browser, 0);
    browser
}

fn turn_to(browser: &mut FileBrowser, item: usize) {
    let only = ListSelection {
        ranges: std::iter::once(item..item + 1).collect(),
        anchor: Some(item),
        cursor: Some(item),
    };
    drop(browser.update(Message::ListSelectionChosen(PANE, only)));
}

fn photo() -> OriginalImagePreview {
    let pixel = Picture::from_rgba(1, 1, vec![0; 4]);
    OriginalImagePreview::Raster {
        raster_handle: pixel.clone(),
        placeholder_handle: pixel,
        width: 100,
        height: 100,
        pixel_width: 100,
        has_alpha: false,
    }
}

/// 正看着的这张读好了。
fn rest(browser: &mut FileBrowser) {
    let path = browser.tab().selected.clone().expect("选着一张");
    let generation = browser.preview_engine.original_image_preview_generation;
    drop(browser.accept_original_image_preview(path, generation, Ok(photo())));
    drop(browser.sync_gallery_neighbours());
}

/// 正在提前读的，各是第几次。
fn being_read(browser: &FileBrowser) -> Vec<(&str, u64)> {
    let photos = browser.gallery_neighbours.photos.iter();
    let mut reading: Vec<_> = photos
        .filter_map(|neighbour| match neighbour.photo {
            Photo::Reading { reading, .. } | Photo::Awaited { reading, .. } => {
                Some((neighbour.path.file_name()?.to_str()?, reading))
            }
            Photo::Read(_) | Photo::Left => None,
        })
        .collect();
    reading.sort();
    reading
}

fn read_ahead(browser: &mut FileBrowser, outcome: Result<OriginalImagePreview, String>) {
    for (_, reading) in being_read(browser)
        .into_iter()
        .map(|(name, reading)| (name.to_owned(), reading))
        .collect::<Vec<_>>()
    {
        let read = Message::GalleryNeighbourRead(reading, outcome.clone());
        drop(browser.update(read));
    }
}

/// 大图是哪张的原图；还没读好的没有。
fn sharp(browser: &FileBrowser) -> Option<&str> {
    match browser.preview_engine.preview.as_ref()? {
        PreviewState::Ready(PreviewContent::Image(ImagePreviewContent::OriginalRaster {
            path,
            ..
        })) => path.file_name()?.to_str(),
        _ => None,
    }
}

#[test]
fn turning_to_either_neighbour_shows_it_sharp_at_once() {
    let mut browser = gallery_of(&["a.jpg", "b.jpg", "c.jpg", "d.jpg"]);
    turn_to(&mut browser, 1);
    assert_eq!(being_read(&browser), [], "正看着的还没读好");
    rest(&mut browser);
    assert_eq!(being_read(&browser).len(), 2);
    read_ahead(&mut browser, Ok(photo()));

    turn_to(&mut browser, 2);
    assert_eq!(sharp(&browser), Some("c.jpg"));
    let next: Vec<_> = being_read(&browser)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(next, ["d.jpg"], "刚翻走的 b 留着，不再读");
    turn_to(&mut browser, 1);
    assert_eq!(sharp(&browser), Some("b.jpg"));
    turn_to(&mut browser, 0);
    assert_eq!(sharp(&browser), None, "走远过的 a 放掉了，要重新读");
}

/// 还在读就翻到它了：等那一次，不从头再读；提前读不了的照常读，等的那次没读成也一样。
#[test]
fn a_neighbour_turned_to_while_it_is_read_is_not_read_twice() {
    let mut browser = gallery_of(&["a.jpg", "b.jpg", "c.jpg", "d.jpg"]);
    rest(&mut browser);
    let reading = being_read(&browser)[0].1;
    turn_to(&mut browser, 1);
    assert_eq!(being_read(&browser), [("b.jpg", reading)]);
    read_ahead(&mut browser, Ok(photo()));
    assert_eq!(sharp(&browser), Some("b.jpg"));

    turn_to(&mut browser, 2);
    let reading = being_read(&browser)[0].1;
    let read_as_usual = browser.accept_gallery_neighbour(reading, Err("动图".to_owned()));
    assert!(read_as_usual.units() > 0);
    drop(browser.sync_gallery_neighbours());
    assert_eq!(being_read(&browser), [], "照常读着它，别的先不读");
}

/// 按住键一路翻：没停下来就不去读前后的。
#[test]
fn nothing_is_read_ahead_while_turning_on() {
    let mut browser = gallery_of(&["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"]);
    rest(&mut browser);
    for item in 2..5 {
        turn_to(&mut browser, item);
        assert_eq!(being_read(&browser), []);
    }
}

/// 文件变了的，提前读好的不算数，正看着的翻回来也要重新读。
#[test]
fn a_photo_changed_on_disk_is_read_again() {
    let mut browser = gallery_of(&["a.jpg", "b.jpg"]);
    rest(&mut browser);
    read_ahead(&mut browser, Ok(photo()));
    let changes = ["a.jpg", "b.jpg"].map(|name| {
        let path = Path::new("/workspace").join(name);
        ResolvedEntryChange::Removed { path }
    });
    drop(browser.apply_entry_changes(Path::new("/workspace"), &changes));
    let photos = &browser.gallery_neighbours.photos;
    assert!(
        photos.iter().all(|kept| matches!(kept.photo, Photo::Left)),
        "{photos:?}"
    );
}

#[test]
fn neighbours_are_let_go_with_the_gallery() {
    let mut browser = gallery_of(&["a.jpg", "b.jpg", "c.jpg"]);
    turn_to(&mut browser, 1);
    rest(&mut browser);
    read_ahead(&mut browser, Ok(photo()));
    assert_eq!(browser.gallery_neighbours.photos.len(), 3);
    drop(browser.select_browser_view_mode(PANE, BrowserViewMode::List));
    drop(browser.sync_gallery_neighbours());
    assert!(browser.gallery_neighbours.photos.is_empty());
}

#[test]
fn only_still_photos_are_read_ahead() {
    let mut browser = gallery_of(&["a.svg", "b.jpg", "c.txt"]);
    turn_to(&mut browser, 1);
    rest(&mut browser);
    assert_eq!(being_read(&browser), []);
}
