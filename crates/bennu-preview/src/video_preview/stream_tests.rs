use std::time::Instant;

use futures::StreamExt;

use super::*;
use crate::video_preview::test_fixtures::video_fixture;

#[tokio::test]
async fn paused_stream_shows_one_frame_then_waits_and_resumes_without_restarting() {
    let directory = tempfile::tempdir().expect("temp dir");
    let Some(path) = video_fixture(directory.path(), "clip.mkv", "160x120", 1, &[]) else {
        return;
    };
    let probe = probe_video_preview(path.clone()).await.expect("probe");
    let video = probe.video.expect("picture");
    let plan = Arc::new(FramePlan::new(
        &video,
        bennu_ui_types::Size::new(1920, 1080),
    ));
    let clock = PlaybackClock::new(false);
    let segment = VideoSegment {
        path,
        plan,
        clock: Arc::clone(&clock),
        generation: 7,
        start: Duration::ZERO,
        subtitle: None,
        speed: PlaybackSpeed::NORMAL,
    };
    let (mut sender, mut frames) = futures::channel::mpsc::channel(4);
    let stream = tokio::spawn(async move { stream_frames(&segment, &mut sender).await });

    // 暂停着也先送第一帧（跳转后停在那一帧要看得见）。
    let first = tokio::time::timeout(Duration::from_secs(5), frames.next())
        .await
        .expect("first frame")
        .expect("message");
    assert!(matches!(
        first,
        PreviewMessage::VideoPreviewFrameLoaded(VideoPreviewFrame { generation: 7, .. })
    ));
    // 暂停中不再出帧。
    assert!(
        tokio::time::timeout(Duration::from_millis(300), frames.next())
            .await
            .is_err()
    );

    let resumed_at = Instant::now();
    clock.resume();
    let mut count = 1;
    while let Some(message) = frames.next().await {
        assert!(matches!(
            message,
            PreviewMessage::VideoPreviewFrameLoaded(_)
        ));
        count += 1;
    }
    stream.await.expect("task").expect("stream");
    // 1 秒 30 帧，按时钟一帧帧放出来，不是一下子倒完。
    assert!((28..=31).contains(&count), "{count}");
    assert!(resumed_at.elapsed() >= Duration::from_millis(800));
}

#[tokio::test]
async fn faster_playback_puts_out_fewer_frames_paced_by_the_faster_clock() {
    let directory = tempfile::tempdir().expect("temp dir");
    let Some(path) = video_fixture(directory.path(), "clip.mkv", "160x120", 2, &[]) else {
        return;
    };
    let probe = probe_video_preview(path.clone()).await.expect("probe");
    let video = probe.video.expect("picture");
    let triple = PlaybackSpeed::STEPS[7];
    let clock = PlaybackClock::new(false);
    clock.set_speed(triple);
    let segment = VideoSegment {
        path,
        plan: Arc::new(FramePlan::new(
            &video,
            bennu_ui_types::Size::new(1920, 1080),
        )),
        clock: Arc::clone(&clock),
        generation: 1,
        start: Duration::ZERO,
        subtitle: None,
        speed: triple,
    };
    let (mut sender, mut frames) = futures::channel::mpsc::channel(4);
    let stream = tokio::spawn(async move { stream_frames(&segment, &mut sender).await });
    // 第一帧到了再走钟：ffmpeg 起来要时间，先走的话开头几帧已经晚了会被丢掉。
    tokio::time::timeout(Duration::from_secs(5), frames.next())
        .await
        .expect("first frame")
        .expect("message");
    let resumed_at = Instant::now();
    clock.resume();
    let mut positions = Vec::new();
    while let Some(message) = frames.next().await {
        if let PreviewMessage::VideoPreviewFrameLoaded(frame) = message {
            positions.push(frame.position);
        }
    }
    stream.await.expect("task").expect("stream");
    // 30 帧的视频三倍速：屏幕上每秒 60 张，也就是视频里每 50 毫秒一帧（不是每秒 90 张）；
    // 两秒的片子三分之二秒放完。
    assert!((36..=40).contains(&positions.len()), "{}", positions.len());
    assert!(positions
        .last()
        .is_some_and(|last| *last >= Duration::from_millis(1900)));
    let elapsed = resumed_at.elapsed();
    assert!(
        (Duration::from_millis(550)..Duration::from_millis(1200)).contains(&elapsed),
        "{elapsed:?}"
    );
}

/// 逐行刷新编码没有关键帧标记：只解关键帧时一帧都出不来，拖动时的画面退回照常跳过去解。
#[tokio::test]
async fn a_stream_without_keyframes_still_shows_a_picture_while_dragging() {
    let directory = tempfile::tempdir().expect("temp dir");
    let path = directory.path().join("refresh.mp4");
    // 逐行刷新是 libx264 的选项，没有这个编码器就跳过。
    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=160x120:rate=30:duration=4")
        .args([
            "-c:v",
            "libx264",
            "-x264-params",
            "intra-refresh=1:keyint=30",
        ])
        .arg(&path)
        .status()
        .is_ok_and(|status| status.success());
    if !made {
        return;
    }
    let probe = probe_video_preview(path.clone()).await.expect("probe");
    let plan = Arc::new(FramePlan::new(
        &probe.video.expect("picture"),
        bennu_ui_types::Size::new(1920, 1080),
    ));
    let position = Duration::from_secs(3);

    assert!(
        decode_still(&path, &plan, position, StillDecode::KeyframesOnly)
            .await
            .is_err()
    );
    assert!(
        load_video_still(path.clone(), plan, position, SeekPrecision::Keyframe)
            .await
            .is_ok()
    );
}
