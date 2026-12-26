//! 图片：铺满、放大、等像素、窗口里的信息和缩放条，动图。

use crate::tondo_panel::tests::animated;
use std::path::PathBuf;
use tondo::Application;

use tondo::{InputEvent, WindowRequests};
use tondo_ui::keyboard::{Key, KeyInput, Modifiers};
use tondo_ui::MAIN_WINDOW;

use crate::engine::test_support::test_engine;
use crate::engine::PreviewLoadSurface;
use crate::image_preview_viewport::PreviewImageViewportMessage;
use crate::preview::{ImagePreviewContent, PreviewContent, PreviewSize, PreviewState};
use crate::preview_message::{ImageStep, PreviewMessage};

use super::{Panel, HEIGHT, WIDTH};

#[test]
fn an_image_that_failed_offers_to_try_again() {
    let path = PathBuf::from("/data/broken.png");
    let mut panel = Panel::showing(PreviewState::ImageError {
        path: path.clone(),
        error: "Could not decode".to_owned(),
    });
    assert!(panel.find("Could not decode").is_some());
    let retry = panel.find("Retry").expect("有重试");
    panel.click(retry);
    assert!(matches!(
        panel.runtime.app().sent[..],
        [PreviewMessage::RetryImagePreview(ref retried)] if *retried == path
    ));
}

/// 哪张都给 [`Host::picture`] 那张。
pub(super) fn a_thumbnail() -> crate::picture::Picture {
    let handle = bennu_ui_types::image::Handle::new(0, PathBuf::from("/cache/thumbnail.png"));
    crate::picture::Picture::Thumbnail(handle)
}

fn red_raster(width: u32, height: u32, has_alpha: bool) -> PreviewState {
    let handle = a_thumbnail();
    PreviewState::Ready(PreviewContent::Image(ImagePreviewContent::OriginalRaster {
        path: PathBuf::from("/data/wide.png"),
        raster_handle: handle.clone(),
        placeholder_handle: handle,
        width,
        height,
        pixel_width: width,
        has_alpha,
    }))
}

/// 换好的图，4:1，和 [`red_raster`] 说的 400×100 一个比例。
pub(super) fn red() -> tondo_ui::Image {
    tondo_ui::Image::from_rgba(4, 1, [255, 0, 0, 255].repeat(4)).expect("四个像素")
}

#[test]
fn an_image_fills_the_panel_width_at_its_own_aspect_ratio() {
    // 400×100 的图在 320 宽的面板里是 320×80，上下正中：160 到 240。
    let panel = Panel::with_picture(red_raster(400, 100, false), Some(red()));
    let [r, g, b, _] = panel.canvas.rgba_at(WIDTH / 2, HEIGHT / 2);
    assert!(r > 200 && g < 50 && b < 50, "中间是图");
    assert_eq!(
        panel.canvas.rgba_at(WIDTH / 2, 150),
        panel.canvas.rgba_at(WIDTH / 2, 20),
        "图上面空着"
    );
    let [r, g, ..] = panel.canvas.rgba_at(2, HEIGHT / 2);
    assert!(r > 200 && g < 50, "小图也放大到顶满宽");
}

#[test]
fn a_transparent_image_waits_on_a_checkerboard_until_its_pixels_are_ready() {
    // 宿主还没换好图：透明图先露出棋盘格，不空着。
    let panel = Panel::with_picture(red_raster(100, 100, true), None);
    let light = panel.canvas.rgba_at(WIDTH / 2 + 2, HEIGHT / 2 + 2);
    let dark = panel.canvas.rgba_at(WIDTH / 2 + 10, HEIGHT / 2 + 2);
    assert_ne!(light, dark, "深浅相间");
}

#[test]
fn an_image_reports_its_room_and_zooms_on_the_wheel() {
    let mut panel = Panel::with_picture(red_raster(400, 100, false), Some(red()));
    assert_eq!(
        panel.runtime.app().sized,
        Some(PreviewSize {
            width: WIDTH as f32,
            height: HEIGHT as f32
        }),
        "量到的大小交给宿主：缩放、拖动按它算"
    );
    panel.runtime.input(
        MAIN_WINDOW,
        InputEvent::Scroll {
            x: 100.0,
            y: 200.0,
            axis: tondo::Axis::Vertical,
            delta: tondo::ScrollDelta::Steps(-1.0),
        },
        &mut WindowRequests::default(),
    );
    assert!(matches!(
        panel.runtime.app().sent[..],
        [PreviewMessage::PreviewImageViewport(
            PreviewLoadSurface::MainWindow,
            PreviewImageViewportMessage::Zoomed(bennu_ui_types::mouse::ScrollDelta::Lines { y, .. }, at),
        )] if y == 1.0 && at == bennu_ui_types::Point::new(100.0, 200.0)
    ));
}

#[test]
fn after_a_click_plus_zooms_in_and_the_arrows_step_through_images() {
    let mut panel = Panel::with_picture(red_raster(400, 100, false), Some(red()));
    panel.click((160.0, 200.0));
    let clicked = panel.runtime.app().sent.len();
    for (key, text) in [(Key::Other, Some("+")), (Key::Right, None)] {
        panel.runtime.input(
            MAIN_WINDOW,
            InputEvent::Key(KeyInput {
                key,
                text: text.map(str::to_owned),
                modifiers: Default::default(),
            }),
            &mut WindowRequests::default(),
        );
    }
    assert!(matches!(
        panel.runtime.app().sent[clicked..],
        [
            PreviewMessage::PreviewImageViewport(
                PreviewLoadSurface::MainWindow,
                PreviewImageViewportMessage::ZoomedIn,
            ),
            PreviewMessage::ImageStepRequested(ImageStep::Next),
        ]
    ));
}

/// 红色像素的范围：最左、最右、最上、最下（含）。
pub(super) fn red_area(panel: &Panel) -> Option<(u32, u32, u32, u32)> {
    let reds: Vec<(u32, u32)> = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .filter(|&(x, y)| panel.canvas.rgba_at(x, y) == [255, 0, 0, 255])
        .collect();
    let left = reds.iter().map(|p| p.0).min()?;
    let right = reds.iter().map(|p| p.0).max()?;
    let top = reds.iter().map(|p| p.1).min()?;
    let bottom = reds.iter().map(|p| p.1).max()?;
    Some((left, right, top, bottom))
}

#[test]
fn an_animated_image_fits_the_panel_at_its_aspect_ratio_and_waits_for_pixels() {
    let waiting = Panel::showing(animated(400, 100));
    assert_eq!(red_area(&waiting), None, "像素还没换好时不画");

    let panel = Panel::with_picture(animated(400, 100), Some(red()));
    let (left, right, top, bottom) = red_area(&panel).expect("画了这一帧");
    assert_eq!((left, right + 1), (0, WIDTH), "按宽铺满");
    assert_eq!(bottom + 1 - top, WIDTH / 4, "高按 4:1");
    let middle = top + (bottom + 1 - top) / 2;
    assert!(middle.abs_diff(HEIGHT / 2) <= 1, "竖着在中间");
}

#[test]
fn in_the_window_an_image_sits_on_black_with_a_zoom_bar_and_i_toggles_its_info() {
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(red_raster(64, 36, false));
    engine.preview_shown_path = Some(PathBuf::from("/data/shown"));
    engine.preview_size = PreviewSize {
        width: 748.0,
        height: 400.0,
    };
    let mut panel = Panel::sized(engine, None, 748);
    assert_eq!(
        panel.canvas.rgba_at(2, 200),
        [0, 0, 0, 255],
        "图片四周是黑的"
    );
    // 指针一动浮出缩放条；没在 1:1 时那个钮写着 1:1。
    panel.runtime.input(
        MAIN_WINDOW,
        InputEvent::PointerMoved { x: 374.0, y: 200.0 },
        &mut WindowRequests::default(),
    );
    panel.frames(30);
    let actual = panel.find("1:1").expect("缩放条浮出来了");
    panel.click(actual);
    panel.click((374.0, 200.0));
    panel.key(Key::Other, Some("i"), Modifiers::default());
    let sent = &panel.runtime.app().sent;
    assert!(
        sent.iter().any(|message| matches!(
            message,
            PreviewMessage::PreviewImageViewport(
                PreviewLoadSurface::StandaloneWindow,
                crate::image_preview_viewport::PreviewImageViewportMessage::FitOrActualToggled
            )
        )),
        "{sent:?}"
    );
    assert!(
        matches!(sent.last(), Some(PreviewMessage::ImageInfoToggled)),
        "窗口里 I 开关信息层：{sent:?}"
    );
}
