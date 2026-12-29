use super::*;
use crate::picker_request::{PickerKind, PickerRequestSpec};

fn session_with_title(title: Option<&str>) -> PickerSession {
    let (reply, _receiver) = tokio::sync::oneshot::channel();
    let base = tempfile::tempdir().unwrap();
    PickerSession::new(
        &PickerRequestSpec {
            kind: PickerKind::SaveFile { default_name: None },
            accept_label: None,
            title: title.map(str::to_string),
            filters: Vec::new(),
            active_filter: None,
            start_folder: None,
            choices: Vec::new(),
        },
        "/req/test".to_string(),
        base.keep(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    )
}

#[test]
fn window_title_prefers_caller_title() {
    let session = session_with_title(Some("导出报告"));
    assert_eq!(session.window_title(), "导出报告");
}

#[test]
fn window_title_falls_back_to_kind_default() {
    let session = session_with_title(None);
    assert_eq!(session.window_title(), bennu_localization::tr!("Save As"));
}

use crate::subscriptions::active_media_streams;

#[test]
fn media_streams_gated_by_engine_activity() {
    // 空闲引擎：四路媒体订阅全部不挂载。
    let daemon = test_daemon();
    let media = active_media_streams(&daemon.preview.engine);
    assert!(!media.audio_tick);
    assert!(!media.video_tick);
    assert!(media.animated_image.is_none());
    assert!(media.video.is_none());
}

#[test]
fn media_streams_active_while_video_preview_is_playing() {
    // 视频播放中：进度 tick 与帧流两路同时挂载。走真实流程：内容到了 → 量好屏幕 → 开播。
    use bennu_preview::preview::{PreviewContent, PreviewState, VideoPreviewDetails};
    use bennu_preview::preview_message::PreviewMessage;
    use bennu_preview::video_preview::{
        VideoColor, VideoPrimaries, VideoProbe, VideoStreamFacts, VideoTransfer, YuvMatrix,
    };
    let mut daemon = test_daemon();
    let engine = &mut daemon.preview.engine;
    let path = std::path::PathBuf::from("/tmp/movie.mp4");
    engine.preview = Some(PreviewState::Loading(path.clone()));
    let probe = VideoProbe {
        video: Some(VideoStreamFacts {
            ordinal: 0,
            codec: "h264".to_owned(),
            width: 640,
            height: 360,
            sample_aspect: (1, 1),
            frame_rate: Some((30, 1)),
            rotation: 0,
            pixel_format: None,
            color: VideoColor {
                matrix: YuvMatrix::Bt709,
                transfer: VideoTransfer::Sdr,
                primaries: VideoPrimaries::Bt709,
            },
            interlaced: false,
            bit_rate: None,
        }),
        ..VideoProbe::default()
    };
    let content = PreviewContent::Video {
        path: path.clone(),
        details: std::sync::Arc::new(VideoPreviewDetails {
            len: 1,
            probe,
            subtitles: Vec::new(),
        }),
        frame: None,
    };
    drop(engine.accept_preview(path.clone(), Ok(content), 1));
    drop(engine.handle(PreviewMessage::VideoPreviewDisplayMeasured(
        path.clone(),
        Some(bennu_ui_types::Size::new(1920, 1080)),
    )));

    let media = active_media_streams(&daemon.preview.engine);
    assert!(!media.audio_tick);
    assert!(media.video_tick);
    assert!(media.video.is_some_and(|segment| segment.path == path));
    assert!(media.animated_image.is_none());
}

/// 设备列表不等有人插拔才来：窗口一开就先给一份。
#[tokio::test]
async fn an_opened_chooser_gets_its_devices_without_waiting_for_a_change() {
    use futures::StreamExt;
    let window = window::Id::unique();
    let first = Box::pin(crate::subscriptions::device_lists(&window))
        .next()
        .await;
    let Some(Message::Session(for_window, SessionMessage::SidebarPartLoaded(part))) = first else {
        panic!("the first thing that arrives is a part of the sidebar");
    };
    assert_eq!(for_window, window);
    assert!(matches!(*part, picker_session::SidebarPart::Devices { .. }));
}
