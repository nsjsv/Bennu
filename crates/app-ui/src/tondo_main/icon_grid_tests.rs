//! 图标够大的几种看法在窗口里：文件夹把里面的照片露出来。

use std::path::Path;

use tondo::Key;

use crate::app::folder_photos::folder_photo_edge;
use crate::app::gallery::{FILM_ICON, LARGE_ICON};
use crate::model::{BrowserViewMode, FolderDisplayMessage, Message};
use crate::thumbnail_cache::ThumbnailCache;
use crate::tondo_main::preview_window::tests::shell;
use crate::tondo_main::test_window::Window;

fn photo(path: &Path) {
    image::RgbImage::from_pixel(64, 48, image::Rgb([200, 30, 30]))
        .save(path)
        .expect("写照片");
}

/// 图标边长是 `side` 的 `folder` 露着几张照片，还没到齐的、只有别的大小的算没露。
fn photos_shown(window: &Window, folder: &Path, side: f32) -> usize {
    let edge = folder_photo_edge(side).expect("这么大的图标露得出照片");
    let browser = window.browser();
    let requests = browser.folder_photos.requests(folder, edge);
    let cache = &browser.thumbnail_cache;
    let photos = requests.iter().filter(|photo| !cache.has_failed(photo));
    let sized = photos.clone().count();
    let made = photos.filter(|photo| cache.ready_for_request(photo).is_some());
    let shown = window.runtime.app().folder_photos(folder, edge);
    match made.count() == sized && shown.iter().all(|(_, image)| image.is_some()) {
        true => shown.len(),
        false => 0,
    }
}

/// 有照片的文件夹露出来，坏了的那张不等；没照片的照常。里面又多了照片，刷新一下跟着换。换了看法，新的大小也露。
#[test]
fn a_folder_lets_its_photos_look_out() {
    let root = tempfile::tempdir().expect("临时目录");
    let (trip, notes) = (root.path().join("trip"), root.path().join("notes"));
    for folder in [&trip, &notes] {
        std::fs::create_dir(folder).expect("建文件夹");
    }
    photo(&trip.join("2.png"));
    std::fs::write(trip.join("1.png"), "不是照片").expect("写坏的");
    std::fs::write(notes.join("a.txt"), "字").expect("写字");
    let mut shell = shell();
    // 真的解码进程在管道那头。
    shell.executor = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("测试里建得了运行时")
        .into();
    let cache = tempfile::tempdir().expect("临时目录");
    shell.browser.thumbnail_cache = ThumbnailCache::new(cache.path().into());
    let mut window = Window::of(shell, BrowserViewMode::Icons, Vec::new());
    window.open_folder(root.path().into());
    let wait_for = |window: &mut Window, side, count| {
        let started = std::time::Instant::now();
        while photos_shown(window, &trip, side) != count {
            assert!(started.elapsed().as_secs() < 20, "照片一直没露出来");
            window.work_for(std::time::Duration::from_millis(5));
            window.woken();
            window.frame();
        }
    };
    let side = window.browser().user_config().icons_icon_side();
    wait_for(&mut window, side, 1);
    assert_eq!(photos_shown(&window, &notes, side), 0);

    photo(&trip.join("3.png"));
    window.key(Key::Function(5));
    wait_for(&mut window, side, 2);

    let config = window.browser().user_config();
    let (tile, content) = (config.tile_icon().0, config.content_icon().0);
    for (view_mode, side) in [
        (BrowserViewMode::Tiles, tile),
        (BrowserViewMode::Content, content),
        (BrowserViewMode::Gallery, FILM_ICON),
    ] {
        window.run(Message::FolderDisplay(FolderDisplayMessage::ViewChosen(
            view_mode,
        )));
        window.frame();
        wait_for(&mut window, side, 2);
    }
    // 画廊里大的那张是它。
    for _ in [&notes, &trip] {
        window.key(Key::Right);
    }
    wait_for(&mut window, LARGE_ICON, 2);
}
