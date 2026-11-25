use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use iced::window::Id;

use crate::engine::test_support::test_engine;
use crate::engine::{PreviewEngine, PreviewLoadSurface};
use crate::preview::{
    AudioPreviewDetails, AudioPreviewPlayback, AudioPreviewPlaybackStatus, ImagePreviewContent,
    PreviewContent, PreviewState, VideoOpening, VideoPreviewDetails, VideoPreviewPlayback,
};

fn audio_content(path: &Path) -> PreviewContent {
    PreviewContent::Audio {
        path: path.to_path_buf(),
        details: Box::new(AudioPreviewDetails {
            len: 1,
            probe: crate::audio_preview::AudioProbe {
                duration: Some(Duration::from_secs(60)),
                duration_is_estimate: false,
                tags: Default::default(),
                stream: Default::default(),
                embedded_cover_stream: None,
                embedded_lyrics: None,
            },
        }),
        cover: None,
        lyrics: None,
    }
}

fn video_content(path: &Path) -> PreviewContent {
    PreviewContent::Video {
        path: path.to_path_buf(),
        details: Arc::new(VideoPreviewDetails {
            len: 1,
            probe: crate::video_preview::VideoProbe {
                duration: Some(Duration::from_secs(60)),
                container: None,
                bit_rate: None,
                video: None,
                audio_tracks: Vec::new(),
                subtitle_tracks: Vec::new(),
            },
            subtitles: Vec::new(),
        }),
        frame: None,
    }
}

/// 侧边面板正显示着一首歌（就绪、没在放）。
fn panel_showing_audio(path: &Path) -> PreviewEngine {
    let mut engine = test_engine(PreviewLoadSurface::RightDockedPanel);
    engine.preview = Some(PreviewState::Ready(audio_content(path)));
    engine.audio_preview = Some(AudioPreviewPlayback::ready(path.to_path_buf()));
    engine
}

fn audio_status(engine: &PreviewEngine) -> Option<AudioPreviewPlaybackStatus> {
    engine
        .audio_preview
        .as_ref()
        .map(|playback| playback.status)
}

#[test]
fn space_hands_the_panel_content_to_the_window_without_reloading() {
    let path = PathBuf::from("/music/song.flac");
    let mut engine = panel_showing_audio(&path);

    assert!(engine.hand_session_to_window().is_some());

    // 内容还是那一份（没有变回「加载中」），窗口开了，声音开始打开。
    assert!(matches!(
        &engine.preview,
        Some(PreviewState::Ready(PreviewContent::Audio { path: shown, .. })) if shown == &path
    ));
    assert_eq!(
        engine.preview_load_surface,
        PreviewLoadSurface::StandaloneWindow
    );
    assert!(engine.preview_window.is_some());
    assert_eq!(
        audio_status(&engine),
        Some(AudioPreviewPlaybackStatus::Loading)
    );
}

#[test]
fn content_still_loading_is_reloaded_instead() {
    let path = PathBuf::from("/photos/a.jpg");
    let mut loading = test_engine(PreviewLoadSurface::RightDockedPanel);
    loading.preview = Some(PreviewState::Loading(path.clone()));
    assert!(loading.hand_session_to_window().is_none());
    assert_eq!(
        loading.preview_load_surface,
        PreviewLoadSurface::RightDockedPanel
    );

    // 缩略图占位：不知道原图多大，开不了合适的窗口。
    let mut placeholder = test_engine(PreviewLoadSurface::RightDockedPanel);
    placeholder.preview = Some(PreviewState::Ready(PreviewContent::Image(
        ImagePreviewContent::Thumbnail {
            path,
            handle: iced::widget::image::Handle::from_rgba(1, 1, vec![0; 4]),
            width: 1,
            height: 1,
            max_edge: 256,
        },
    )));
    assert!(placeholder.hand_session_to_window().is_none());
    assert!(placeholder.preview_window.is_none());
}

#[test]
fn closing_hands_the_content_back_to_the_panel_and_goes_quiet() {
    let path = PathBuf::from("/music/song.flac");
    let mut engine = test_engine(PreviewLoadSurface::StandaloneWindow);
    engine.preview = Some(PreviewState::Ready(audio_content(&path)));
    engine.preview_shown_path = Some(path.clone());
    engine.preview_window = Some(Id::unique());
    engine.image_info_visible = true;
    // 声音输出还没开好：开好了也不能在面板里自己响起来。
    engine.audio_preview = Some(AudioPreviewPlayback::loading(path.clone()));

    let (closed, _) = engine.hand_session_to_panel();

    assert!(closed.is_some());
    assert!(engine.preview_window.is_none());
    assert!(matches!(
        &engine.preview,
        Some(PreviewState::Ready(PreviewContent::Audio { .. }))
    ));
    assert_eq!(engine.preview_shown_path, Some(path));
    assert_eq!(
        engine.preview_load_surface,
        PreviewLoadSurface::RightDockedPanel
    );
    assert_eq!(
        audio_status(&engine),
        Some(AudioPreviewPlaybackStatus::Ready)
    );
    assert!(!engine.image_info_visible);
}

#[test]
fn a_video_plays_in_the_window_and_shows_a_still_back_in_the_panel() {
    let path = PathBuf::from("/videos/clip.mp4");
    let mut engine = test_engine(PreviewLoadSurface::RightDockedPanel);
    engine.preview = Some(PreviewState::Ready(video_content(&path)));
    engine.video_preview = Some(VideoPreviewPlayback::ready(
        path,
        Some(Duration::from_secs(60)),
        false,
    ));
    let opening = |engine: &PreviewEngine| {
        engine
            .video_preview
            .as_ref()
            .map(|playback| playback.opening)
    };

    // 屏幕还没量好：量好就播。
    assert!(engine.hand_session_to_window().is_some());
    assert_eq!(opening(&engine), Some(VideoOpening::Play));

    drop(engine.hand_session_to_panel());
    assert_eq!(opening(&engine), Some(VideoOpening::ShowStill));
}
