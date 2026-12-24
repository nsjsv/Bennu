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

/// 可变帧率、画面比声音晚开始、从中间开始放：每一帧都在片源写的那一刻出来。
#[tokio::test]
async fn frames_come_at_the_times_written_in_the_file() {
    let directory = tempfile::tempdir().expect("temp dir");
    // 第一秒每 0.1 秒一帧，之后每 0.04 秒一帧；整条画面晚 0.2 秒开始。
    let uneven = [
        ["-f", "lavfi"],
        ["-i", "sine=duration=2"],
        ["-c:a", "pcm_s16le"],
        [
            "-vf",
            "select='if(lt(t,1),not(mod(n,3)),1)',setpts=PTS+0.2/TB",
        ],
        ["-fps_mode", "vfr"],
    ]
    .concat();
    let Some(path) = video_fixture(directory.path(), "uneven.mkv", "160x120", 2, &uneven) else {
        return;
    };
    let probe = probe_video_preview(path.clone()).await.expect("probe");
    let plan = Arc::new(FramePlan::new(
        &probe.video.expect("picture"),
        bennu_ui_types::Size::new(1920, 1080),
    ));
    let shown_from = async |start: u64| {
        let clock = PlaybackClock::new(false);
        clock.seek(Duration::from_millis(start));
        clock.resume();
        let segment = VideoSegment {
            path: path.clone(),
            plan: Arc::clone(&plan),
            clock,
            generation: 1,
            start: Duration::from_millis(start),
            subtitle: None,
            speed: PlaybackSpeed::NORMAL,
        };
        let (mut sender, mut frames) = futures::channel::mpsc::channel(4);
        let stream = tokio::spawn(async move { stream_frames(&segment, &mut sender).await });
        let mut positions = Vec::new();
        while let Some(message) = frames.next().await {
            if let PreviewMessage::VideoPreviewFrameLoaded(frame) = message {
                positions.push(frame.position.as_millis() as u64);
            }
        }
        stream.await.expect("task").expect("stream");
        positions
    };
    let whole = shown_from(0).await;
    // ffmpeg 起来得慢时开头会掉几帧，来了的都在写的时刻上（容器里精确到毫秒）。
    let on_time = |position: &u64| match position.checked_sub(200) {
        Some(since) if since < 1000 => since % 100 == 0,
        Some(since) => (since - 1000) % 100 % 33 <= 1,
        None => false,
    };
    assert!(whole.iter().all(on_time), "{whole:?}");
    assert!(whole.len() > 30, "{whole:?}");
    let later = shown_from(1100).await;
    assert!(
        later.iter().all(|at| *at >= 1100 && on_time(at)),
        "{later:?}"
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

/// 放一段真视频时跟不跟得上：`CLIPS` 是空格隔开的文件，`SHOWN` 是画成多大（默认 2560x1440）。
/// `cargo test --profile fast -p bennu-preview stream_costs -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "要真视频，量时间"]
async fn stream_costs() {
    start_hwaccel_detection();
    let shown = std::env::var("SHOWN").unwrap_or_else(|_| "2560x1440".to_owned());
    let (width, height) = shown.split_once('x').expect("宽x高");
    let (width, height) = (width.parse().expect("宽"), height.parse().expect("高"));
    for path in std::env::var("CLIPS").expect("CLIPS").split_whitespace() {
        let path = std::path::PathBuf::from(path);
        let probe = probe_video_preview(path.clone()).await.expect("probe");
        let plan = FramePlan::new(
            &probe.video.expect("picture"),
            bennu_ui_types::Size::new(2560, 1440),
        );
        let clock = PlaybackClock::new(false);
        let segment = VideoSegment {
            path: path.clone(),
            plan: Arc::new(plan),
            clock: Arc::clone(&clock),
            generation: 1,
            start: Duration::ZERO,
            subtitle: None,
            speed: PlaybackSpeed::NORMAL,
        };
        let expected = probe
            .duration
            .expect("duration")
            .div_duration_f64(segment.plan.frame_length());
        let (mut sender, mut frames) = futures::channel::mpsc::channel(2);
        let before = cpu_seconds();
        let stream = tokio::spawn(async move { stream_frames(&segment, &mut sender).await });
        let (mut late, mut drawing) = (Vec::new(), Vec::new());
        while let Some(message) = frames.next().await {
            let PreviewMessage::VideoPreviewFrameLoaded(frame) = message else {
                continue;
            };
            clock.resume();
            late.push((clock.position().as_secs_f64() - frame.position.as_secs_f64()) * 1e3);
            let started = Instant::now();
            frame.picture.frame().scaled(width, height);
            drawing.push(started.elapsed().as_secs_f64() * 1e3);
        }
        stream.await.expect("task").expect("stream");
        let cpu = cpu_seconds() - before;
        let count = late.len();
        late.sort_by(f64::total_cmp);
        drawing.sort_by(f64::total_cmp);
        println!(
            "{}: 该有 {expected:.0} 帧，给了 {count}；晚到 中位 {:.1} / 99% {:.1} / 最多 {:.1} ms；界面里贴 99% {:.2} ms；每帧 CPU {:.1} ms",
            path.file_name().expect("name").to_string_lossy(),
            late[count / 2],
            late[count * 99 / 100],
            late[count - 1],
            drawing[count * 99 / 100],
            cpu * 1e3 / count as f64,
        );
    }
}

/// 自己和跑完的子进程一共用了多少秒 CPU。
fn cpu_seconds() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").expect("stat");
    let fields = stat
        .rsplit(')')
        .next()
        .expect("名字后面")
        .split_whitespace();
    let ticks = fields
        .skip(11)
        .take(4)
        .map(|field| field.parse::<f64>().expect("数"))
        .sum::<f64>();
    ticks / 100.0
}
