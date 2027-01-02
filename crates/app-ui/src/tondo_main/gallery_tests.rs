use std::path::Path;
use std::time::{Duration, Instant};

use bennu_preview::picture::Picture;
use bennu_preview::preview::ImagePreviewContent;
use file_core::{DirectoryEntry, DirectoryMetadataAvailability, EntryMetadata, FileKind};
use thumbnails::{CachedThumbnail, ThumbnailRequest};
use tondo::{Application, Canvas, InputEvent, Key, KeyInput, Modifiers, PointerButton, Rect, Size};
use tondo_ui::{InPlace, List, Picture as TondoPicture, ZoomImage, MAIN_WINDOW};

use crate::model::{BrowserViewMode, ListColumnKind, PreviewContent, PreviewState};
use crate::thumbnail_cache::LIST_THUMBNAIL_EDGE;
use crate::tondo_main::entry_line::facts;
use crate::tondo_main::test_window::Window;
use crate::tondo_main::MainShell;

fn gallery(names: &[&str]) -> Window {
    let entries: Vec<_> = (names.iter())
        .map(|name| {
            let path = Path::new("/files").join(name);
            DirectoryEntry::new(path, FileKind::File, EntryMetadata::default(), false)
        })
        .collect();
    Window::showing(BrowserViewMode::Gallery, entries)
}

/// 大图下面的名字在哪。
fn name(window: &Window) -> (f64, f64) {
    let name = window.runtime.bounds_of::<InPlace<MainShell>>(MAIN_WINDOW)[0];
    (f64::from(name.x + 8), f64::from(name.y + name.height / 2))
}

/// 左右键、上下键都是前一项、后一项；还没选着时从第一项（正显示着的）开始。
#[test]
fn arrows_turn_to_the_neighbours() {
    let mut window = gallery(&["a", "b", "c"]);
    assert_eq!(window.chosen(), None);
    window.press(window.blank_of(0), PointerButton::Primary);
    for (key, chosen) in [
        (Key::Right, "a"),
        (Key::Right, "b"),
        (Key::Down, "c"),
        (Key::Right, "c"),
        (Key::Left, "b"),
        (Key::Up, "a"),
    ] {
        window.key(key);
        assert_eq!(window.chosen().as_deref(), Some(chosen));
    }
}

/// 大图下面的名字和别的看法里一样，选着它时点一下就改名；没选着的点了不改。
#[test]
fn the_name_under_the_picture_renames_what_is_chosen() {
    let mut window = gallery(&["a.txt", "b.txt"]);
    window.press(name(&window), PointerButton::Primary);
    assert_eq!(window.browser().renaming, None);

    let film = window.runtime.bounds_of::<List<MainShell>>(MAIN_WINDOW)[0];
    let middle = f64::from(film.x + film.width / 2);
    let second = (middle + 20.0, f64::from(film.y + film.height / 2));
    window.press(second, PointerButton::Primary);
    assert_eq!(window.chosen().as_deref(), Some("b.txt"));
    window.press(name(&window), PointerButton::Primary);
    let renaming = window.browser().renaming.as_deref();
    assert_eq!(renaming, Some(Path::new("/files/b.txt")));
}

/// 满屏的照片一张张翻：收了按键到动画走完，每一帧多久。只有优化构建的耗时有意义，所以平时不跑：
/// `cargo test --profile fast -p app-ui --bins photos_turn -- --ignored --nocapture`。
#[test]
#[ignore = "只在优化构建里量"]
fn photos_turn_without_dropping_frames() {
    let names: Vec<String> = (0..40).map(|number| format!("{number:02}.jpg")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    for (width, height, scale) in [
        (2560, 1440, 2.0),
        (3840, 2160, 3.0),
        (5120, 2880, 4.0),
        (7680, 4320, 6.0),
    ] {
        let mut window = gallery(&names);
        let size = Size { width, height };
        window.runtime.configure(MAIN_WINDOW, size, scale);
        window.canvas = Canvas::new(width, height);
        window.settle();
        let photos = [40, 200].map(|shade| {
            let pixels = [shade, 90, 255 - shade, 255].repeat((width * height) as usize);
            tondo::Image::from_rgba(width, height, pixels).expect("像素数对得上")
        });
        // 一张张翻，和按住不放：好几张同时在路上。
        for (pace, turns, held_for) in [("一张张", 12, 30), ("按住", 36, 3)] {
            window.key(Key::Home);
            let mut frames = Vec::new();
            for turn in 0..turns {
                let started = Instant::now();
                window.input(right());
                let mut spent = started.elapsed();
                let photo = photos[turn % 2].clone();
                for frame in 0..held_for {
                    let started = Instant::now();
                    // 照片在下一帧就读好了：旧的一张正往下一张化。
                    if frame == 1 {
                        let photo = photo.clone();
                        window.begin(move |shell| show(shell, photo));
                    }
                    window.frame();
                    frames.push(spent + started.elapsed());
                    spent = Duration::ZERO;
                }
            }
            frames.sort();
            println!(
                "{width}×{height} {pace}：中间 {:.2?}，百里挑一 {:.2?}，最慢 {:.2?}",
                frames[frames.len() / 2],
                frames[frames.len() * 99 / 100],
                frames[frames.len() - 1],
            );
        }
    }
}

/// 选着的那张读好了。
fn show(shell: &mut MainShell, photo: tondo::Image) {
    let path = shell.browser.tab().selected.clone().expect("翻到了一张");
    let engine = &mut shell.browser.preview_engine;
    let (width, height) = (photo.width(), photo.height());
    engine.preview = Some(PreviewState::Ready(PreviewContent::Image(
        ImagePreviewContent::OriginalRaster {
            path: path.clone(),
            raster_handle: Picture::Decoded(photo.clone()),
            placeholder_handle: Picture::Decoded(photo),
            width,
            height,
            pixel_width: width,
            has_alpha: false,
        },
    )));
    engine.preview_shown_path = Some(path);
}

/// 翻到下一张：原来那张的小图从大图那里飞回自己的格子，新的从自己的格子长大。照片读得慢、中间先留着旧的也一样。
#[test]
fn turning_sends_the_photo_back_to_its_place_in_the_strip() {
    let mut window = gallery(&["a.jpg", "b.jpg", "c.jpg"]);
    let photo = tondo::Image::from_rgba(300, 200, vec![200; 300 * 200 * 4]).expect("像素数对得上");
    window.press(window.blank_of(0), PointerButton::Primary);
    window.key(Key::Right);
    let first = photo.clone();
    window.change(move |shell| show(shell, first));
    window.settle();
    let large = window.runtime.bounds_of::<ZoomImage>(MAIN_WINDOW)[0].width;

    window.input(right());
    window.frame();
    window.begin(move |shell| show(shell, photo));
    let widest = |sizes: Vec<Rect>| sizes.into_iter().map(|size| size.width).max();
    let mut small = Vec::new();
    let mut grown = Vec::new();
    for _ in 0..40 {
        window.frame();
        small.push(widest(
            window.runtime.bounds_of::<TondoPicture>(MAIN_WINDOW),
        ));
        // 换走的那一份藏起来之前也还在树上，新的排在前面。
        grown.push(window.runtime.bounds_of::<ZoomImage>(MAIN_WINDOW)[0].width);
    }
    let icon = small[39];
    assert!(
        small[0] > Some(large * 2 / 3),
        "从大图那么大出发：{small:?}"
    );
    assert!(small.is_sorted_by(|a, b| a >= b) && icon < Some(large / 4));
    assert!(grown[0] < large / 3, "从小图那么大出发：{grown:?}");
    assert!(grown.is_sorted() && grown[39] == large, "{grown:?}");
}

/// 按住连着翻，有的一翻过去就读好了、有的要等一下：每一张都从大图那里飞回去，停下来都在自己的格子里。
#[test]
fn holding_the_key_sends_every_photo_home() {
    let names: Vec<String> = (0..12).map(|number| format!("{number:02}.jpg")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut window = gallery(&names);
    let photo = tondo::Image::from_rgba(300, 200, vec![200; 300 * 200 * 4]).expect("像素数对得上");
    window.press(window.blank_of(0), PointerButton::Primary);
    window.key(Key::Right);
    let first = photo.clone();
    window.change(move |shell| show(shell, first));
    window.settle();
    let widest_icon = |window: &Window| {
        let icons = window.runtime.bounds_of::<TondoPicture>(MAIN_WINDOW);
        icons.iter().map(|at| at.width).max().expect("小图那一条")
    };
    let icon = widest_icon(&window);

    for turn in 0..9 {
        window.input(right());
        for _ in 0..turn % 3 {
            window.frame();
        }
        let large = window.runtime.bounds_of::<ZoomImage>(MAIN_WINDOW)[0].width;
        let photo = photo.clone();
        window.begin(move |shell| show(shell, photo));
        window.frame();
        let away = widest_icon(&window);
        assert!(
            away >= large * 9 / 10,
            "第 {turn} 下：大图 {large}，飞着的 {away}"
        );
        window.frame();
        window.frame();
    }
    window.settle();
    assert_eq!(widest_icon(&window), icon);
}

/// 照片读得久，先换成了它的图标：读好以后从图标那么大长开，不一下子撑满。
#[test]
fn a_photo_that_took_long_grows_out_of_its_icon() {
    let mut window = gallery(&["a.jpg", "b.jpg", "c.jpg"]);
    let photo = tondo::Image::from_rgba(300, 200, vec![200; 300 * 200 * 4]).expect("像素数对得上");
    window.press(window.blank_of(0), PointerButton::Primary);
    window.input(right());
    for _ in 0..60 {
        window.frame();
    }
    window.begin(move |shell| show(shell, photo));
    let mut large = Vec::new();
    for _ in 0..40 {
        window.frame();
        large.push(window.runtime.bounds_of::<ZoomImage>(MAIN_WINDOW)[0].width);
    }
    assert!(large[0] < large[39] / 2, "从图标那么大出发：{large:?}");
    assert!(large.is_sorted(), "{large:?}");
}

/// 手上有缩略图的照片：按下去下一帧就画着它，不等读文件。
#[test]
fn a_photo_with_a_thumbnail_shows_in_the_very_next_frame() {
    let mut window = gallery(&["a.jpg", "b.jpg"]);
    window.press(window.blank_of(0), PointerButton::Primary);
    window.key(Key::Right);
    window.change(|shell| {
        let entry = shell.browser.tab().entries[1].clone();
        let request = ThumbnailRequest::for_entry(&entry, LIST_THUMBNAIL_EDGE).expect("是图片");
        let thumbnail = CachedThumbnail {
            key: request.key(),
            source: request.source.clone(),
            output: "/没有这个文件.png".into(),
            width: 96,
            height: 64,
            cache_hit: true,
            source_version: request.metadata,
        };
        let cache = &mut shell.browser.thumbnail_cache;
        cache.insert_ready(thumbnail, LIST_THUMBNAIL_EDGE);
    });
    window.settle();
    assert!(window
        .runtime
        .bounds_of::<ZoomImage>(MAIN_WINDOW)
        .is_empty());
    window.input(right());
    window.frame();
    assert_eq!(window.runtime.bounds_of::<ZoomImage>(MAIN_WINDOW).len(), 1);
}

fn right() -> InputEvent {
    InputEvent::Key(KeyInput {
        key: Key::Right,
        text: None,
        modifiers: Modifiers::default(),
    })
}

/// 名字下面写多大、什么时候改的；还没读到的先不写，文件夹没数出来有几项以前也不写。
#[test]
fn the_line_below_a_name_says_only_what_is_known() {
    let window = gallery(&[]);
    let metadata = |len, filesystem_availability| EntryMetadata {
        len,
        modified: Some(std::time::UNIX_EPOCH),
        filesystem_availability,
        ..EntryMetadata::default()
    };
    let line = |kind, metadata| {
        let entry = DirectoryEntry::new("/files/a.png".into(), kind, metadata, false);
        let columns = [ListColumnKind::Size, ListColumnKind::Modified];
        facts(window.browser(), &entry, Some("a".to_owned()), &columns)
    };
    let unread = metadata(0, DirectoryMetadataAvailability::Pending);
    assert_eq!(line(FileKind::File, unread), ("a".to_owned(), false));
    let read = metadata(2048, DirectoryMetadataAvailability::Complete);
    let (photo, whole) = line(FileKind::File, read.clone());
    assert!(photo.starts_with("a · 2") && whole, "{photo}");
    assert_eq!(photo.matches(" · ").count(), 2);
    let (folder, whole) = line(FileKind::Directory, read);
    assert!(
        folder.matches(" · ").count() == 1 && !whole,
        "还没数：{folder}"
    );
}
