use std::path::PathBuf;

use crate::picture::Picture;

use crate::document_preview::PageFit;
use crate::engine::test_support::test_engine;
use crate::engine::{PreviewEngine, PreviewLoadSurface};
use crate::image_preview_viewport::PreviewImageViewportMessage;
use crate::original_image_preview::OriginalImagePreview;
use crate::preview::{
    DisplayMetrics, ImagePreviewContent, PreviewContent, PreviewSize, PreviewState,
};

const PANEL: PreviewSize = PreviewSize {
    width: 800.0,
    height: 600.0,
};

const PANEL_SURFACE: PreviewLoadSurface = PreviewLoadSurface::MainWindow;
const WINDOW_SURFACE: PreviewLoadSurface = PreviewLoadSurface::StandaloneWindow;

fn engine() -> PreviewEngine {
    test_engine(PANEL_SURFACE)
}

/// 原图 3200×2400，按屏幕大小解成 1600×1200。
fn screen_sized_photo(engine: &mut PreviewEngine) -> (PathBuf, u64) {
    let path = PathBuf::from("/workspace/photo.jpg");
    let generation = engine.next_original_image_preview_generation();
    engine.preview = Some(PreviewState::Ready(PreviewContent::Image(
        ImagePreviewContent::OriginalRaster {
            path: path.clone(),
            raster_handle: Picture::from_rgba(1, 1, vec![0; 4]),
            placeholder_handle: Picture::from_rgba(1, 1, vec![0; 4]),
            width: 3200,
            height: 2400,
            pixel_width: 1600,
            has_alpha: false,
        },
    )));
    (path, generation)
}

fn full_photo() -> OriginalImagePreview {
    OriginalImagePreview::Raster {
        raster_handle: Picture::from_rgba(1, 1, vec![0; 4]),
        placeholder_handle: Picture::from_rgba(1, 1, vec![0; 4]),
        width: 3200,
        height: 2400,
        pixel_width: 3200,
        has_alpha: false,
    }
}

fn shown_pixel_width(engine: &PreviewEngine) -> u32 {
    match &engine.preview {
        Some(PreviewState::Ready(PreviewContent::Image(ImagePreviewContent::OriginalRaster {
            pixel_width,
            ..
        }))) => *pixel_width,
        other => panic!("not a raster: {other:?}"),
    }
}

#[test]
fn actual_size_follows_the_display_scale_and_toggles_back_to_fit() {
    let mut engine = engine();
    engine.accept_preview_display(Some(DisplayMetrics {
        pixels: bennu_ui_types::Size::new(2560, 1600),
        scale_factor: 2.0,
    }));
    screen_sized_photo(&mut engine);

    // 适应窗口 800 宽、两倍缩放：3200 像素的 1:1 是 2 倍。
    drop(engine.update_preview_image_viewport(
        PANEL_SURFACE,
        PreviewImageViewportMessage::ActualSizeRequested,
        PANEL,
    ));
    assert_eq!(engine.image_viewports.panel.scale, 2.0);

    drop(engine.update_preview_image_viewport(
        PANEL_SURFACE,
        PreviewImageViewportMessage::FitOrActualToggled,
        PANEL,
    ));
    assert!(!engine.image_viewports.panel.is_zoomed());
    assert_eq!(engine.display_scale(), 2.0);
    assert_eq!(
        engine.image_decode_bound().fit(10_000, 10_000),
        (1600, 1600)
    );
}

#[test]
fn magnifying_past_the_decoded_pixels_asks_for_the_original_once() {
    let mut engine = engine();
    let (path, generation) = screen_sized_photo(&mut engine);

    // 1.5 倍还在 1600 像素以内。
    let task = engine.update_preview_image_viewport(
        PANEL_SURFACE,
        PreviewImageViewportMessage::Zoomed(
            bennu_ui_types::mouse::ScrollDelta::Lines { x: 0.0, y: 4.0 },
            bennu_ui_types::Point::new(10.0, 10.0),
        ),
        PANEL,
    );
    assert_eq!(task.units(), 0);
    let task = engine.update_preview_image_viewport(
        PANEL_SURFACE,
        PreviewImageViewportMessage::ActualSizeRequested,
        PANEL,
    );
    assert_eq!(task.units(), 1);
    let again = engine.update_preview_image_viewport(
        PANEL_SURFACE,
        PreviewImageViewportMessage::ZoomedIn,
        PANEL,
    );
    assert_eq!(again.units(), 0);

    let scale = engine.image_viewports.panel.scale;
    drop(engine.accept_original_image_preview(path.clone(), generation, Ok(full_photo())));
    assert_eq!(shown_pixel_width(&engine), 3200);
    assert_eq!(engine.image_viewports.panel.scale, scale);
}

#[test]
fn an_original_nobody_asked_for_does_not_replace_the_shown_image() {
    let mut engine = engine();
    let (path, generation) = screen_sized_photo(&mut engine);
    drop(engine.accept_original_image_preview(path, generation, Ok(full_photo())));
    assert_eq!(shown_pixel_width(&engine), 1600);
}

/// 只拉大预览区域、不缩放：适应窗口的图跟着变大，同样的放大倍数要的像素超过了已解出的，
/// 也要去要原图。区域没变时什么都不做（宿主每条消息后都会问一次）。
#[test]
fn widening_the_surface_asks_for_more_pixels_without_zooming() {
    let mut engine = engine();
    screen_sized_photo(&mut engine);
    // 适应 800 宽时放大 1.9 倍显示 1520 像素，还在已解出的 1600 以内。
    engine.image_viewports.panel.scale = 1.9;
    assert_eq!(
        engine
            .preview_surface_resized(PANEL, PageFit::Width)
            .units(),
        0
    );

    let wider = PreviewSize {
        width: 1000.0,
        height: 750.0,
    };
    assert_eq!(
        engine
            .preview_surface_resized(wider, PageFit::Width)
            .units(),
        1
    );
    assert_eq!(
        engine
            .preview_surface_resized(wider, PageFit::Width)
            .units(),
        0
    );
}

/// 超大图（整张解超过 64 MB）放大后拉大窗口：开始切块（之后读露出来的块），不整张解。
#[test]
fn a_huge_picture_starts_tiling_when_the_surface_grows() {
    let mut engine = engine();
    engine.next_original_image_preview_generation();
    engine.preview = Some(PreviewState::Ready(PreviewContent::Image(
        ImagePreviewContent::OriginalRaster {
            path: PathBuf::from("/workspace/huge.jpg"),
            raster_handle: Picture::from_rgba(1, 1, vec![0; 4]),
            placeholder_handle: Picture::from_rgba(1, 1, vec![0; 4]),
            width: 12000,
            height: 9000,
            pixel_width: 3840,
            has_alpha: false,
        },
    )));
    // 适应 800 宽时放大 4.5 倍显示 3600 像素，屏幕那张够用。
    engine.image_viewports.panel.scale = 4.5;
    assert_eq!(
        engine
            .preview_surface_resized(PANEL, PageFit::Width)
            .units(),
        0
    );

    let task = engine.preview_surface_resized(
        PreviewSize {
            width: 1000.0,
            height: 750.0,
        },
        PageFit::Width,
    );

    assert_eq!(task.units(), 1);
    assert!(matches!(
        engine.zoom_tiles,
        Some(crate::engine::zoom_tiles::ZoomTilesState::Building)
    ));
    assert!(!engine.full_image_requested);
}

/// 空格窗口开着、侧边也显示着同一张：各缩放各的，在一边放大、拖动不带着另一边动。
#[test]
fn the_window_and_the_panel_zoom_on_their_own() {
    let mut engine = test_engine(WINDOW_SURFACE);
    screen_sized_photo(&mut engine);
    let wheel = |y| {
        PreviewImageViewportMessage::Zoomed(
            bennu_ui_types::mouse::ScrollDelta::Lines { x: 0.0, y },
            bennu_ui_types::Point::new(600.0, 400.0),
        )
    };

    drop(engine.update_preview_image_viewport(WINDOW_SURFACE, wheel(4.0), PANEL));
    drop(engine.update_preview_image_viewport(
        WINDOW_SURFACE,
        PreviewImageViewportMessage::PanStarted(bennu_ui_types::Point::new(600.0, 400.0)),
        PANEL,
    ));
    drop(engine.update_preview_image_viewport(
        WINDOW_SURFACE,
        PreviewImageViewportMessage::PointerMoved(bennu_ui_types::Point::new(500.0, 350.0)),
        PANEL,
    ));
    let window = engine.image_viewports.window;
    assert!(window.is_zoomed());
    assert_ne!(window.offset, bennu_ui_types::Point::ORIGIN);
    assert_eq!(engine.image_viewports.panel, Default::default());

    drop(engine.update_preview_image_viewport(PANEL_SURFACE, wheel(2.0), PANEL));
    assert!(engine.image_viewports.panel.is_zoomed());
    assert_eq!(engine.image_viewports.window, window);
}

/// 补像素只跟拿着会话的面：窗口开着时侧边放大到超过屏幕那张也不去要原图（块、SVG 细节
/// 只有一份视口几何，跟着窗口）；窗口自己放大照常要。
#[test]
fn only_the_surface_holding_the_session_asks_for_more_pixels() {
    let mut engine = test_engine(WINDOW_SURFACE);
    screen_sized_photo(&mut engine);

    let panel = engine.update_preview_image_viewport(
        PANEL_SURFACE,
        PreviewImageViewportMessage::ActualSizeRequested,
        PANEL,
    );
    assert_eq!(panel.units(), 0);
    assert!(!engine.full_image_requested);

    let window = engine.update_preview_image_viewport(
        WINDOW_SURFACE,
        PreviewImageViewportMessage::ActualSizeRequested,
        PANEL,
    );
    assert_eq!(window.units(), 1);
}
