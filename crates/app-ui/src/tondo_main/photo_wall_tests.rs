//! 窗口里的照片墙：照片照自己的长宽比占地方，没有图的是方卡片，名字只在选中的那张上。

use std::path::Path;
use std::time::{Duration, Instant};

use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use thumbnails::ThumbnailRequest;
use tondo::{PointerButton, Rect};
use tondo_ui::{HoverCaption, InPlace, MAIN_WINDOW};

use crate::app::photo_shapes::wall_photo_edge;
use crate::model::{BrowserViewMode, Message};
use crate::thumbnail_cache::ThumbnailCache;
use crate::tondo_main::preview_window::tests::shell;
use crate::tondo_main::test_window::{run, Window};
use crate::tondo_main::MainShell;

fn entry(name: &str, shape: f32) -> DirectoryEntry {
    let path = Path::new("/files").join(name);
    let entry = DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false);
    entry.learn_photo_shape(shape);
    entry
}

fn photos(window: &Window) -> Vec<Rect> {
    let runtime = &window.runtime;
    runtime.bounds_of::<HoverCaption<MainShell>>(MAIN_WINDOW)
}

fn shape(photo: Rect) -> f32 {
    photo.width as f32 / photo.height as f32
}

/// 窗口看着 `folder`，照片是真的解码进程做出来的，缩略图放在 `cache` 里。
fn window_onto(folder: &Path, cache: &Path) -> Window {
    let mut shell = shell();
    // 真的解码进程在管道那头。
    shell.executor = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("测试里建得了运行时")
        .into();
    shell.browser.thumbnail_cache = ThumbnailCache::new(cache.into());
    let mut window = Window::of(shell, BrowserViewMode::PhotoWall, Vec::new());
    window.open_folder(folder.into());
    window
}

fn middle(rect: Rect) -> (f64, f64) {
    (
        f64::from(rect.x + rect.width / 2),
        f64::from(rect.y + rect.height / 2),
    )
}

/// 哪几张照片上写着名字。
fn names(window: &Window) -> Vec<bool> {
    let names = window.runtime.bounds_of::<InPlace<MainShell>>(MAIN_WINDOW);
    names.iter().map(|name| name.width > 0).collect()
}

/// 真的照片：在沙箱里读了文件头就按它的长宽比排，不等缩略图。
#[test]
fn photos_take_the_room_their_own_shape_wants() {
    let folder = tempfile::tempdir().expect("临时目录");
    for (name, width, height) in [("1.png", 120, 60), ("2.png", 60, 120), ("3.png", 90, 60)] {
        image::RgbImage::from_pixel(width, height, image::Rgb([200, 30, 30]))
            .save(folder.path().join(name))
            .expect("写照片");
    }
    std::fs::write(folder.path().join("4.png"), "不是照片").expect("写坏的");
    std::fs::write(folder.path().join("5.txt"), "字").expect("写字");
    let cache = tempfile::tempdir().expect("临时目录");
    let mut window = window_onto(folder.path(), cache.path());
    window.work_and_draw_until(
        |browser| {
            let entries = &browser.tab().entries;
            entries.len() == 5 && entries.iter().all(|entry| entry.photo_shape().is_some())
        },
        Window::frame,
    );
    window.work_for(Duration::from_millis(20));
    window.woken();
    window.settle();
    let shapes: Vec<f32> = window
        .browser()
        .wall_shapes(window.browser().active_pane_id())[..]
        .into();
    assert_eq!(shapes, [2.0, 0.5, 1.5, 4.0 / 3.0, 1.0]);
    let photos = photos(&window);
    for (photo, wanted) in photos.iter().zip([2.0, 0.5, 1.5]) {
        assert!(
            (shape(*photo) - wanted).abs() < 0.03,
            "{photo:?} 要 {wanted}"
        );
    }
}

/// 名字只写在选中的那张上，别的连排都不排；点它就改名，和别的看法一样。
#[test]
fn only_the_chosen_photo_wears_its_name() {
    let few = [
        entry("a.jpg", 1.5),
        entry("b.jpg", 0.7),
        entry("c.jpg", 1.0),
    ];
    let mut window = Window::showing(BrowserViewMode::PhotoWall, few.to_vec());
    assert_eq!(names(&window), [false; 3]);
    let second = photos(&window)[1];
    window.press(middle(second), PointerButton::Primary);
    window.settle();
    assert_eq!(window.chosen().as_deref(), Some("b.jpg"));
    assert_eq!(names(&window), [false, true, false]);

    let name = window.runtime.bounds_of::<InPlace<MainShell>>(MAIN_WINDOW)[1];
    window.press(middle(name), PointerButton::Primary);
    let renaming = window.browser().renaming.as_deref();
    assert_eq!(renaming, Some(Path::new("/files/b.jpg")));
}

/// 右键不改选中：原来选的那张名字还在，菜单对着的那张也写着，看得出点的是哪张。
#[test]
fn a_menu_leaves_the_chosen_name_up_and_names_what_it_is_for() {
    let few = ["a.jpg", "b.jpg", "c.jpg"].map(|name| entry(name, 1.0));
    let mut window = Window::showing(BrowserViewMode::PhotoWall, few.to_vec());
    let photos = photos(&window);
    window.press(middle(photos[0]), PointerButton::Primary);
    window.press(middle(photos[1]), PointerButton::Secondary);
    window.settle();
    assert!(window.menu_is_open());
    assert_eq!(names(&window), [true, true, false]);
}

/// 透着的图也看得出占着哪一块；选中了框只在边上，不从图里透出来。
#[test]
fn a_see_through_picture_sits_on_a_plate() {
    let folder = tempfile::tempdir().expect("临时目录");
    image::RgbaImage::new(120, 80)
        .save(folder.path().join("glass.png"))
        .expect("写照片");
    let cache = tempfile::tempdir().expect("临时目录");
    let mut window = window_onto(folder.path(), cache.path());
    let edge = wall_photo_edge(window.browser().user_config().photo_wall_row());
    window.work_and_draw_until(
        |browser| {
            let glass = browser.tab().entries.first();
            let request = glass.and_then(|glass| ThumbnailRequest::for_entry(glass, edge));
            let cache = &browser.thumbnail_cache;
            request.is_some_and(|request| cache.ready_for_request(&request).is_some())
        },
        Window::frame,
    );
    window.work_for(Duration::from_millis(20));
    window.woken();
    window.settle();
    let glass = photos(&window)[0];
    let (x, y) = middle(glass);
    let seen = |window: &Window| window.canvas.rgba_at(x as u32, y as u32);
    let (page_x, page_y) = window.blank_of(0);
    let page = window.canvas.rgba_at(page_x as u32, page_y as u32);
    let plate = seen(&window);
    assert_ne!(plate, page);
    window.press((x, y), PointerButton::Primary);
    window.settle();
    assert_eq!(window.chosen().as_deref(), Some("glass.png"));
    assert_eq!(seen(&window), plate);
}

/// 换了看法，看得见的还是那几项，要的缩略图却不一样大：再报一次。
#[test]
fn another_look_at_the_same_few_items_is_reported_again() {
    let few = [entry("a.jpg", 1.5), entry("b.jpg", 0.7)];
    for to in [BrowserViewMode::Icons, BrowserViewMode::PhotoWall] {
        let mut window = Window::showing(BrowserViewMode::List, few.to_vec());
        let pane = window.browser().active_pane_id();
        window.change(move |shell| shell.browser.tab_mut().choose_view_mode(to));
        let shown = window.browser().grid_items_shown(pane).expect("报过了");
        assert_eq!(shown.iter().cloned().flatten().count(), 2, "{to:?}");
    }
}

/// 十万张照片，滚着的时候一批批知道了多大：收一批、重排、画，一共多久。只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --profile fast -p app-ui --bins learning_shapes -- --ignored --nocapture`。
#[test]
#[ignore = "只在优化构建里量"]
fn learning_shapes_of_many_photos_fits_in_a_frame() {
    const COUNT: usize = 100_000;
    let shapes = [1.5, 0.67, 1.33, 1.78, 0.75];
    let entries: Vec<_> = (0..COUNT)
        .map(|number| {
            let path = Path::new("/files").join(format!("{number:06}.jpg"));
            DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
        })
        .collect();
    let mut window = Window::showing(BrowserViewMode::PhotoWall, entries.clone());
    let mut times = Vec::new();
    for batch in 0..50 {
        let first = batch * 200;
        let read = entries[first..first + 200].to_vec();
        for (number, entry) in read.iter().enumerate() {
            entry.learn_photo_shape(shapes[number % shapes.len()]);
        }
        let started = Instant::now();
        window.begin(|shell| run(shell, Message::PhotoShapesRead(read)));
        let taken_in = started.elapsed();
        window.paint();
        times.push((taken_in, started.elapsed() - taken_in));
        window.settle();
    }
    let first = times.remove(0);
    let taken_in = times.iter().map(|(taken_in, _)| *taken_in).max();
    let drawn = times.iter().map(|(_, drawn)| *drawn).max();
    println!("收一批、重排和画：头一批 {first:.2?}，往后最慢 {taken_in:.2?} {drawn:.2?}");
}
