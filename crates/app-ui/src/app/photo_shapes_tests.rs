//! 照片墙各项的长宽比：没变就是同一份，看得见的先读、再是后面的；读头交给真的解码进程。

use super::*;
use crate::config::default_user_config;
use crate::model::{BrowserLocation, BrowserPane, BrowserPaneLayout, BrowserTab, SplitAxis};
use file_core::EntryMetadata;

const PANE: BrowserPaneId = BrowserPaneId::PRIMARY;

fn wall_of(names: impl Iterator<Item = String>) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory("/photos".into());
    let entries = names.map(|name| {
        let path = Path::new("/photos").join(name);
        DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
    });
    browser.tab_mut().entries = entries.collect();
    drop(browser.select_browser_view_mode(PANE, BrowserViewMode::PhotoWall));
    browser
}

fn numbered(count: usize) -> FileBrowser {
    wall_of((0..count).map(|number| format!("{number:05}.jpg")))
}

/// 排着要读的是哪几个。
fn unseen(browser: &FileBrowser) -> Vec<usize> {
    let unseen = browser.photo_shapes.unseen.values().flatten();
    let number = |(entry, _): &Unseen| {
        let name = entry.name().to_string_lossy();
        name.trim_end_matches(".jpg").parse().expect("名字是数")
    };
    unseen.map(number).collect()
}

#[test]
fn the_wall_is_laid_again_only_when_a_shape_on_it_changed() {
    let mut browser = numbered(4);
    let first = browser.wall_shapes(PANE);
    assert_eq!(first[..], [PHOTO; 4]);
    assert!(Rc::ptr_eq(&first, &browser.wall_shapes(PANE)));

    browser.reshape_walls([Path::new("/elsewhere/00002.jpg")].into_iter());
    assert!(
        Rc::ptr_eq(&first, &browser.wall_shapes(PANE)),
        "知道了的在别处"
    );

    let third = Path::new("/photos/00002.jpg");
    browser.learn_shape_of_thumbnail(third, (100, 200));
    let second = browser.wall_shapes(PANE);
    assert_eq!(second[..], [PHOTO, PHOTO, 0.5, PHOTO]);
    browser.learn_shape_of_thumbnail(third, (201, 400));
    assert!(
        Rc::ptr_eq(&second, &browser.wall_shapes(PANE)),
        "缩略图取了整，差一点不算变"
    );
    browser.learn_shape_of_thumbnail(third, (0, 0));
    assert!(Rc::ptr_eq(&second, &browser.wall_shapes(PANE)));
}

#[test]
fn what_is_in_sight_is_read_first_then_what_comes_next_then_what_is_above() {
    let mut browser = numbered(5000);
    drop(browser.show_grid_items(PANE, std::iter::once(4900..4930).collect()));
    browser.photo_shapes.reading = false;
    browser.want_photo_shapes(PANE);
    assert_eq!(unseen(&browser), Vec::from_iter(4900..4930));

    read_all(&mut browser);
    browser.want_photo_shapes(PANE);
    let wanted = unseen(&browser);
    assert_eq!(wanted.len(), AT_A_TIME);
    assert_eq!((wanted[0], wanted[69]), (4930, 4999));
    assert_eq!((wanted[70], wanted[199]), (4899, 4770), "近的先读");

    read_all(&mut browser);
    browser.want_photo_shapes(PANE);
    assert_eq!(unseen(&browser)[0], 4769, "读过的不再读");
}

/// 挑好的都读完了。
fn read_all(browser: &mut FileBrowser) {
    for (entry, _) in browser.photo_shapes.unseen.drain().flat_map(|(_, unseen)| unseen) {
        entry.learn_photo_shape(1.0);
    }
}

/// 分屏两边都是照片墙：一边全读过了，不把另一边要读的挤掉。
#[test]
fn a_wall_with_nothing_left_to_read_does_not_hold_back_the_other() {
    let mut browser = numbered(60);
    let mut read = BrowserTab::directory(1, "/photos".into());
    read.choose_view_mode(BrowserViewMode::PhotoWall);
    read.entries = numbered(60).tab().entries.clone();
    for entry in read.entries.iter() {
        entry.learn_photo_shape(1.0);
    }
    let second = BrowserPaneId(1);
    browser.panes.push(BrowserPane::new(second, read));
    browser.pane_layout = BrowserPaneLayout::Split {
        axis: SplitAxis::Horizontal,
        first: PANE,
        second,
        active: PANE,
        first_portion: 500,
    };
    browser.photo_shapes = PhotoShapes::default();
    browser.accept_photo_shapes(&[]);
    assert_eq!(unseen(&browser).len(), SCREENFUL);
}

#[test]
fn nothing_far_below_is_read_until_it_comes_near() {
    let mut browser = numbered(5000);
    drop(browser.show_grid_items(PANE, std::iter::once(0..30).collect()));
    for entry in browser.tab().entries.iter().take(30 + AHEAD) {
        entry.learn_photo_shape(1.0);
    }
    browser.photo_shapes.reading = false;
    browser.want_photo_shapes(PANE);
    assert!(unseen(&browser).is_empty());
}
