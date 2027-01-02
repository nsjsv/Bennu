//! 大图在窗口里：文件夹把里面的照片露出来。

use std::path::Path;

use tondo::Key;

use super::*;
use crate::model::BrowserViewMode;
use crate::thumbnail_cache::ThumbnailCache;
use crate::tondo_main::preview_window::tests::shell;
use crate::tondo_main::test_window::Window;

fn photo(path: &Path) {
    image::RgbImage::from_pixel(64, 48, image::Rgb([200, 30, 30]))
        .save(path)
        .expect("写照片");
}

/// `folder` 露着几张照片，还没到齐的算没露。
fn photos_shown(window: &Window, folder: &Path) -> usize {
    let edge = folder_photo_edge(window.browser().user_config().icons_icon_edge());
    let photos = window.runtime.app().folder_photos(folder, edge);
    let all_here = photos.iter().all(|(_, image)| image.is_some());
    if all_here {
        photos.len()
    } else {
        0
    }
}

/// 有照片的文件夹露出来，坏了的那张不等；没照片的照常。里面又多了照片，刷新一下跟着换。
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
    let wait_for = |window: &mut Window, count| {
        let started = std::time::Instant::now();
        while photos_shown(window, &trip) != count {
            assert!(started.elapsed().as_secs() < 20, "照片一直没露出来");
            window.work_for(std::time::Duration::from_millis(5));
            window.woken();
            window.frame();
        }
    };
    wait_for(&mut window, 1);
    assert_eq!(photos_shown(&window, &notes), 0);

    photo(&trip.join("3.png"));
    window.key(Key::Function(5));
    wait_for(&mut window, 2);
}
