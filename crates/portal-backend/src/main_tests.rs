use super::*;
use crate::picker_request::{PickerKind, PickerRequestSpec};

/// 指针移动只在跟着指针走时才作为消息：选择窗按住左键期间每次都要，松开后只记录；
/// 没有底部控制条的预览窗只记录。
#[test]
fn pointer_moves_become_messages_only_while_something_follows_them() {
    let follows_every_move = |daemon: &PickerDaemon, window| {
        matches!(pointer_follow(daemon, window), PointerFollow::Moves(_))
    };
    let mut daemon = test_daemon();
    let picker = window::Id::unique();
    assert!(matches!(
        pointer_follow(&daemon, picker),
        PointerFollow::Still
    ));
    drop(update(
        &mut daemon,
        Message::WindowLeftPressed { window: picker },
    ));
    assert!(follows_every_move(&daemon, picker));
    drop(update(
        &mut daemon,
        Message::PreviewPointerReleased { window: picker },
    ));
    assert!(!follows_every_move(&daemon, picker));

    let preview = window::Id::unique();
    daemon.preview.engine.preview_window = Some(preview);
    assert!(matches!(
        pointer_follow(&daemon, preview),
        PointerFollow::Still
    ));
}
/// 拖放线程借着选择窗：关窗管理器的关闭请求和顶栏的关闭按钮都先放掉它（等线程退完），关窗命令
/// 在 update 返回后才执行。
#[test]
fn closing_a_chooser_window_lets_go_of_its_drag_and_drop_first() {
    let mut daemon = test_daemon();
    let requested = window::Id::unique();
    let clicked = window::Id::unique();
    for window in [requested, clicked] {
        daemon
            .natives
            .insert(window, native_window::NativeWindowState::without_thread());
    }

    drop(update(
        &mut daemon,
        Message::WindowCloseRequested(requested),
    ));
    drop(window_frames::handle_window_control(
        &mut daemon,
        clicked,
        bennu_theme::window_controls::WindowControlKind::Close,
    ));

    assert!(daemon.natives.is_empty());
}

use crate::subscriptions::active_media_streams;
use crate::view::session_window_title;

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
    assert_eq!(session_window_title(&session), "导出报告");
}

#[test]
fn window_title_falls_back_to_kind_default() {
    let session = session_with_title(None);
    assert_eq!(
        session_window_title(&session),
        bennu_localization::tr!("Save As")
    );
}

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
        Some(iced::Size::new(1920, 1080)),
    )));

    let media = active_media_streams(&daemon.preview.engine);
    assert!(!media.audio_tick);
    assert!(media.video_tick);
    assert!(media.video.is_some_and(|segment| segment.path == path));
    assert!(media.animated_image.is_none());
}
