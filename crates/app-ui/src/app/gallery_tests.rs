use std::path::{Path, PathBuf};

use bennu_preview::picture::Picture;
use bennu_preview::preview::ImagePreviewContent;
use file_core::{DirectoryEntry, EntryMetadata, FileKind};

use super::super::main_window_preview::PreviewSpot;
use crate::app::FileBrowser;
use crate::config::default_user_config;
use crate::model::{
    BrowserLocation, BrowserPaneId, BrowserViewMode, ListSelection, Message, PreviewContent,
    PreviewState,
};

const PANE: BrowserPaneId = BrowserPaneId::PRIMARY;

/// 一个文件夹，里面依次是 `00.txt`、`01.txt`……，用画廊看着。
fn gallery_of(count: usize) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().entries = (0..count)
        .map(|index| {
            DirectoryEntry::new(
                PathBuf::from(format!("/workspace/{index:02}.txt")),
                FileKind::File,
                EntryMetadata::default(),
                false,
            )
        })
        .collect();
    look_as(&mut browser, BrowserViewMode::Gallery);
    browser
}

/// 换看法，再照平时那样在出口收敛一次。
fn look_as(browser: &mut FileBrowser, view_mode: BrowserViewMode) {
    drop(browser.select_browser_view_mode(PANE, view_mode));
    drop(browser.sync_right_dock_panels());
}

fn only(item: usize) -> ListSelection {
    ListSelection {
        ranges: std::iter::once(item..item + 1).collect(),
        anchor: Some(item),
        cursor: Some(item),
    }
}

fn pictured(browser: &FileBrowser) -> Option<&Path> {
    browser.gallery_entry(PANE).map(DirectoryEntry::path)
}

#[test]
fn nothing_chosen_shows_the_first_item_without_choosing_it() {
    let mut browser = gallery_of(3);
    assert_eq!(pictured(&browser), Some(Path::new("/workspace/00.txt")));
    assert_eq!(browser.tab().selected, None);
    assert!(browser.tab().selected_paths.is_empty());
    assert!(browser.main_window_shows_preview(), "大图里就在读它");

    drop(browser.update(Message::ListSelectionChosen(PANE, only(2))));
    assert_eq!(pictured(&browser), Some(Path::new("/workspace/02.txt")));
    assert_eq!(pictured(&gallery_of(0)), None);
}

/// 右键不是点：菜单开着，大图还是原来那一项。
#[test]
fn a_menu_on_another_item_leaves_the_picture_alone() {
    let mut browser = gallery_of(6);
    drop(browser.update(Message::ListSelectionChosen(PANE, only(2))));
    drop(browser.update(Message::MenuTargeted(PANE, None, only(4))));
    assert_eq!(pictured(&browser), Some(Path::new("/workspace/02.txt")));
    drop(browser.update(Message::FileMenuActed));
    assert_eq!(pictured(&browser), Some(Path::new("/workspace/04.txt")));
}

/// 会话只有一份：画廊开着归画廊，预览面板开着也让给它；换回列表时面板接着画同一份，不重读；哪儿都不画了就放下。
#[test]
fn the_gallery_takes_the_preview_from_the_panel_and_gives_it_back() {
    let mut browser = gallery_of(3);
    browser.right_dock.toggle_visible();
    drop(browser.update(Message::ListSelectionChosen(PANE, only(1))));
    // 认得出还是不是这一份：重读的话先是「正在读」。
    browser.preview_engine.preview = Some(PreviewState::Error("这一份".to_owned()));
    assert_eq!(browser.preview_spot(), Some(PreviewSpot::Gallery));

    look_as(&mut browser, BrowserViewMode::List);
    assert_eq!(browser.preview_spot(), Some(PreviewSpot::Panel));
    assert!(browser.main_window_shows_preview());
    assert!(matches!(
        &browser.preview_engine.preview,
        Some(PreviewState::Error(mark)) if mark == "这一份"
    ));

    look_as(&mut browser, BrowserViewMode::Gallery);
    browser.right_dock.toggle_visible();
    look_as(&mut browser, BrowserViewMode::List);
    assert_eq!(browser.preview_spot(), None);
    assert!(browser.preview_engine.preview.is_none());
}

fn photo_gallery() -> FileBrowser {
    let mut browser = gallery_of(0);
    browser.tab_mut().entries = std::iter::once(DirectoryEntry::new(
        PathBuf::from("/workspace/photo.jpg"),
        FileKind::File,
        EntryMetadata::default(),
        false,
    ))
    .collect();
    browser
}

fn split(browser: &mut FileBrowser) {
    drop(browser.toggle_split_view());
    drop(browser.sync_right_dock_panels());
}

/// 恢复的会话里没在用的那一边只有缩略图可画：要一张大的，不拿小图放大，同一张只要一次。
#[test]
fn a_resting_gallery_never_seen_asks_for_one_large_thumbnail() {
    let mut browser = photo_gallery();
    assert_eq!(browser.sync_gallery_pictures().units(), 0, "用着的画预览");
    split(&mut browser);
    assert_eq!(browser.sync_gallery_pictures().units(), 1);
    assert_eq!(browser.sync_gallery_pictures().units(), 0);
}

/// 分屏时让出会话的那一边接着画看过的那张清楚的；换回来还没读好时也是它；读好了、换了一项就放掉。
#[test]
fn the_picture_left_behind_stays_sharp() {
    let mut browser = photo_gallery();
    let pixel = Picture::from_rgba(1, 1, vec![0; 4]);
    let original =
        PreviewState::Ready(PreviewContent::Image(ImagePreviewContent::OriginalRaster {
            path: PathBuf::from("/workspace/photo.jpg"),
            raster_handle: pixel.clone(),
            placeholder_handle: pixel,
            width: 100,
            height: 100,
            pixel_width: 100,
            has_alpha: false,
        }));
    browser.preview_engine.preview = Some(original.clone());
    split(&mut browser);
    drop(browser.sync_gallery_pictures());
    assert!(browser.kept_gallery_picture(PANE).is_some());

    browser.activate_pane(PANE);
    browser.preview_engine.preview = Some(PreviewState::Loading("/workspace/photo.jpg".into()));
    drop(browser.sync_gallery_pictures());
    assert!(browser.kept_gallery_picture(PANE).is_some(), "还没读好");
    browser.preview_engine.preview = Some(original);
    drop(browser.sync_gallery_pictures());
    assert!(browser.gallery_pictures.kept.is_empty(), "读好了画会话里的");
}
