use std::path::PathBuf;
use std::sync::Arc;

use super::*;
use crate::engine::{default_preview_size, PreviewEngine, PreviewEngineConfig};
use crate::preview::{PreviewContent, PreviewState, PreviewWindowProfile, VideoPreviewDetails};
use crate::preview_config::PreviewFileSizeLimits;
use crate::video_preview::VideoProbe;
use bennu_ui_types::window;

fn engine_with_video(surface: PreviewLoadSurface) -> PreviewEngine {
    let mut engine = PreviewEngine::new(
        PreviewEngineConfig {
            directory_expand_levels: 1,
            extension_rules: Default::default(),
            size_limits: PreviewFileSizeLimits::with_default_limits(),
        },
        default_preview_size(PreviewWindowProfile::Regular),
    );
    engine.preview_load_surface = surface;
    let path = PathBuf::from("/videos/clip.mkv");
    let details = Arc::new(VideoPreviewDetails {
        len: 1,
        probe: VideoProbe::default(),
        subtitles: Vec::new(),
    });
    engine.preview = Some(PreviewState::Ready(PreviewContent::Video {
        path: path.clone(),
        details: Arc::clone(&details),
        frame: None,
    }));
    drop(engine.open_video_preview(&path, &details));
    engine
}

#[tokio::test]
async fn the_window_or_the_main_window_goes_fullscreen_and_back() {
    let mut window = engine_with_video(PreviewLoadSurface::StandaloneWindow);
    window.preview_window = Some(window::Id::unique());
    drop(window.toggle_video_fullscreen());
    assert_eq!(
        window.video_fullscreen,
        Some(VideoFullscreen::PreviewWindow)
    );
    drop(window.toggle_video_fullscreen());
    assert_eq!(window.video_fullscreen, None);

    let mut panel = engine_with_video(PreviewLoadSurface::RightDockedPanel);
    drop(panel.toggle_video_fullscreen());
    assert_eq!(panel.video_fullscreen, Some(VideoFullscreen::MainWindow));
    drop(panel.leave_video_fullscreen());
    assert_eq!(panel.video_fullscreen, None);
}

#[tokio::test]
async fn a_double_click_toggles_fullscreen_without_toggling_playback() {
    let mut engine = engine_with_video(PreviewLoadSurface::RightDockedPanel);
    let status = engine.video_preview.as_ref().expect("video").status;
    drop(engine.video_surface_pressed());
    drop(engine.video_surface_pressed());
    assert_eq!(engine.video_fullscreen, Some(VideoFullscreen::MainWindow));
    assert_eq!(engine.video_preview.as_ref().expect("video").status, status);
}

#[tokio::test]
async fn closing_the_fullscreen_preview_window_forgets_fullscreen() {
    let mut engine = engine_with_video(PreviewLoadSurface::StandaloneWindow);
    engine.preview_window = Some(window::Id::unique());
    drop(engine.toggle_video_fullscreen());
    engine.close_preview_window();
    assert_eq!(engine.video_fullscreen, None);
}
