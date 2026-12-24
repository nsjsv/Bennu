//! 视频预览的解码：ffprobe 打开时读一次信息（`probe`），ffmpeg 按屏幕大小出 YUV 帧
//! （`frames`），画面交给 `video_surface` 在显卡上换颜色、缩放。

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::mpsc::Sender as IcedSender;
use futures::{SinkExt, Stream};
use tokio::time;
use tondo_ui::Subscription;

use crate::preview::VideoPreviewFrame;
use crate::preview_config::PlaybackSpeed;
use crate::preview_message::PreviewMessage;
use crate::video_surface::VideoPicture;

mod clock;
mod frame_times;
mod frames;
mod hwaccel;
mod probe;
mod storyboard;
mod subtitles;
#[cfg(test)]
pub(crate) mod test_fixtures;

pub(crate) use clock::PlaybackClock;
pub(crate) use frames::FramePlan;
use frames::StillDecode;
pub use frames::{SeekPrecision, FALLBACK_DISPLAY};
pub use hwaccel::start_detection as start_hwaccel_detection;
pub use probe::{VideoColor, VideoPrimaries, VideoProbe, VideoStreamFacts, VideoTransfer, YuvMatrix};
pub(crate) use probe::{AudioTrack, SubtitleTrack, VideoProbeError};
pub(crate) use storyboard::{
    storyboard_cell_size, storyboard_cells, StoryboardSheet, CELL_LONG_EDGE,
};
pub(crate) use storyboard::VideoStoryboard;
pub use subtitles::{
    default_subtitle, find_external_subtitles, prepare_subtitle, subtitle_choices,
};
pub use subtitles::{SubtitleBurn, SubtitleChoice};

/// 等声音放完时隔这么久看一眼。
const SOUND_CHECK: Duration = Duration::from_millis(50);
/// 解码一直跟不上时，画面最久这么一会儿换一张：晚了也给，不冻在那里。
const LONGEST_FREEZE: Duration = Duration::from_millis(100);

pub(crate) async fn probe_video_preview(path: PathBuf) -> Result<VideoProbe, VideoProbeError> {
    tokio::task::spawn_blocking(move || probe::probe_video_blocking(&path))
        .await
        .map_err(|error| VideoProbeError::Failed(format!("could not inspect video: {error}")))?
}

/// `position` 处的一帧（静止画面、拖动时的预览、进度条缩略图）。
pub(crate) async fn load_video_still(
    path: PathBuf,
    plan: Arc<FramePlan>,
    position: Duration,
    precision: SeekPrecision,
) -> Result<Arc<VideoPicture>, String> {
    match precision {
        // 只解关键帧最快；整条流没有关键帧标记时这样出不来画面（ffmpeg 很快就退出），再跳过去照常解。
        SeekPrecision::Keyframe => {
            match decode_still(&path, &plan, position, StillDecode::KeyframesOnly).await {
                Ok(picture) => Ok(picture),
                Err(_) => decode_still(&path, &plan, position, StillDecode::FirstAfterSeek).await,
            }
        }
        SeekPrecision::Exact => decode_still(&path, &plan, position, StillDecode::Exact).await,
    }
}

async fn decode_still(
    path: &Path,
    plan: &FramePlan,
    position: Duration,
    decode: StillDecode,
) -> Result<Arc<VideoPicture>, String> {
    let mut child = frames::still_command(path, plan, position, decode)
        .spawn()
        .map_err(|error| format!("could not start ffmpeg: {error}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "could not read the video frame from ffmpeg".to_owned())?;
    let errors = child.stderr.take().expect("stderr 接了管道");
    let (_, errors) = frame_times::split_from_errors(errors);
    let picture = frames::read_picture(&mut stdout, plan)
        .await
        .map_err(|error| format!("could not read the video frame: {error}"))?;
    let status = child
        .wait()
        .await
        .map_err(|error| format!("could not finish ffmpeg: {error}"))?;
    match picture {
        Some(picture) => Ok(Arc::new(prepared(picture).await)),
        None => Err(ffmpeg_failure(status, errors).await),
    }
}

/// 照上次画的大小先在后台转好颜色、缩好：一帧要几毫秒到十几毫秒，留到画的时候做会拖住界面。
async fn prepared(picture: VideoPicture) -> VideoPicture {
    tokio::task::spawn_blocking(move || {
        picture.frame().prepare();
        picture
    })
    .await
    .expect("转颜色不会崩，运行时关掉前也不会取消它")
}

/// 一段连续解码：从 `start` 起，直到播完或被跳转换掉。暂停不结束这一段。
#[derive(Debug, Clone)]
pub struct VideoSegment {
    pub path: PathBuf,
    pub plan: Arc<FramePlan>,
    pub clock: Arc<PlaybackClock>,
    pub generation: u64,
    pub start: Duration,
    /// 要烧进画面的字幕；换字幕会开新的一段（代数变），不参与订阅身份。
    pub subtitle: Option<Arc<SubtitleBurn>>,
    /// 定出帧帧率；同字幕，换倍速会开新的一段。
    pub speed: PlaybackSpeed,
}

// 订阅身份是路径 + 代数 + 起点：暂停、继续、进度刷新都不重建 ffmpeg。
impl Hash for VideoSegment {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.path.hash(state);
        self.generation.hash(state);
        self.start.hash(state);
    }
}

/// 帧流订阅：第一帧马上送（跳转后暂停着也能看到那一帧），之后按时钟到点再送。
pub fn video_preview_subscription(segment: VideoSegment) -> Subscription<PreviewMessage> {
    Subscription::run_with(segment, video_stream)
}

fn video_stream(segment: &VideoSegment) -> impl Stream<Item = PreviewMessage> + 'static {
    let segment = segment.clone();
    bennu_ui_types::stream::channel(2, async move |mut output| {
        let path = segment.path.clone();
        let generation = segment.generation;
        let message = match stream_frames(&segment, &mut output).await {
            Ok(()) => PreviewMessage::VideoPreviewFinished(path, generation),
            Err(error) => PreviewMessage::VideoPreviewFailed(path, generation, error),
        };
        let _ = output.send(message).await;
        futures::future::pending().await
    })
}

async fn stream_frames(
    segment: &VideoSegment,
    output: &mut IcedSender<PreviewMessage>,
) -> Result<(), String> {
    let VideoSegment {
        path,
        plan,
        clock,
        start,
        subtitle,
        speed,
        ..
    } = segment;
    let plan = &plan.at_speed(*speed);
    let hwaccel = hwaccel::decoder().await;
    let mut child = frames::stream_command(path, plan, *start, hwaccel, subtitle.as_deref())
        .spawn()
        .map_err(|error| format!("could not start ffmpeg: {error}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "could not read video frames from ffmpeg".to_owned())?;
    let errors = child.stderr.take().expect("stderr 接了管道");
    let (mut times, errors) = frame_times::split_from_errors(errors);
    let mut read_next = async || match frames::read_picture(&mut stdout, plan).await {
        // 时间在画面之前就写出来了。
        Ok(Some(picture)) => match times.recv().await {
            Some(time) => Ok(Some((picture, time))),
            None => Err("ffmpeg gave a frame without its time".to_owned()),
        },
        Ok(None) => Ok(None),
        Err(error) => Err(format!("could not read video frames: {error}")),
    };

    let mut pace = Pace {
        clock,
        frame_length: plan.frame_length(),
        next_due: *start,
        shown_at: None,
    };
    let mut frame = read_next().await?;
    while let Some((picture, time)) = frame {
        // 等这一帧到点的时候读着下一帧：读一帧、转一帧、等，轮着来的话 4K 一帧的时间不够用。
        let (shown, next) = tokio::join!(pace.show(picture, time, segment, output), read_next());
        shown?;
        frame = next?;
    }
    let status = child
        .wait()
        .await
        .map_err(|error| format!("could not finish ffmpeg: {error}"))?;
    if pace.shown_at.is_none() && !status.success() {
        return Err(ffmpeg_failure(status, errors).await);
    }
    pace.finish().await;
    Ok(())
}

/// 一段里什么时候放哪一帧。
struct Pace<'a> {
    clock: &'a PlaybackClock,
    frame_length: Duration,
    /// 下一帧大概在哪一刻：片源没给它写时间时用。
    next_due: Duration,
    /// 上一张给界面的时刻；还没给过是 `None`。
    shown_at: Option<Instant>,
}

impl Pace<'_> {
    /// 到点了把一帧交给界面。晚了一帧以上就不显示：声音照常，画面掉帧，而不是越拖越慢。
    async fn show(
        &mut self,
        picture: VideoPicture,
        time: Option<Duration>,
        segment: &VideoSegment,
        output: &mut IcedSender<PreviewMessage>,
    ) -> Result<(), String> {
        let due = time.unwrap_or(self.next_due);
        self.next_due = due + self.frame_length;
        if self.is_too_late(due) {
            return Ok(());
        }
        let picture = prepared(picture).await;
        // 第一帧马上给：暂停着跳转过去也看得见。
        if self.shown_at.is_some() {
            self.clock.wait_until(due).await;
            if self.is_too_late(due) {
                return Ok(());
            }
        }
        self.shown_at = Some(Instant::now());
        output
            .send(PreviewMessage::VideoPreviewFrameLoaded(VideoPreviewFrame {
                path: segment.path.clone(),
                generation: segment.generation,
                position: due,
                picture: Arc::new(picture),
            }))
            .await
            .map_err(|_| "video preview window was closed".to_owned())
    }

    fn is_too_late(&self, due: Duration) -> bool {
        self.shown_at
            .is_some_and(|shown_at| shown_at.elapsed() < LONGEST_FREEZE)
            && self.clock.position() >= due + self.frame_length
    }

    /// 最后一帧也要放够时间；声音比画面长的，等声音放完。
    async fn finish(&self) {
        self.clock.wait_until(self.next_due).await;
        while self.clock.sound_is_playing() {
            time::sleep(SOUND_CHECK).await;
        }
    }
}

async fn ffmpeg_failure(
    status: std::process::ExitStatus,
    errors: tokio::task::JoinHandle<Vec<u8>>,
) -> String {
    let stderr = errors.await.expect("读报错的任务不会崩，也没人取消它");
    let stderr = String::from_utf8_lossy(&stderr);
    match stderr.lines().rev().find(|line| !line.trim().is_empty()) {
        Some(line) => format!("could not decode the video: {}", line.trim()),
        None => format!("could not decode the video: {status}"),
    }
}

#[cfg(test)]
#[path = "video_preview/stream_tests.rs"]
mod stream_tests;
