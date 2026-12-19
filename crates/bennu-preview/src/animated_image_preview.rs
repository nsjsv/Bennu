use std::path::{Path, PathBuf};
use std::time::Duration;

use bennu_localization::tr;
use iced::futures::channel::mpsc::Sender as IcedSender;
use iced::futures::{SinkExt, Stream};
use iced::widget::image as iced_image;
use sandboxed_decoding::{AnimationFrame, DecodeError, DecoderPool, SourceFile};
use tokio::time;
use tondo_ui::Subscription;

use crate::preview_message::PreviewMessage;

/// 和解码进程里的上限一样：这里先拦，给用户看原因。
const ANIMATED_IMAGE_PREVIEW_MAX_RGBA_BYTES: usize = 128 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct AnimatedImageFrame {
    pub path: PathBuf,
    pub generation: u64,
    pub position: Duration,
    pub delay: Duration,
    pub handle: iced_image::Handle,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct AnimatedImagePreview {
    path: PathBuf,
    current_frame: iced_image::Handle,
    previous_frame: Option<iced_image::Handle>,
    generation: u64,
    position: Duration,
    stream_start_position: Duration,
    duration: Option<Duration>,
    playback: AnimatedImagePlayback,
    is_seeking: bool,
    is_finished: bool,
    width: u32,
    height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimatedImagePlayback {
    Static,
    Animated,
}

impl AnimatedImagePreview {
    pub fn new(
        path: PathBuf,
        first_frame: AnimatedImageFrame,
        generation: u64,
        duration: Option<Duration>,
        playback: AnimatedImagePlayback,
    ) -> Result<Self, String> {
        if first_frame.width == 0 || first_frame.height == 0 {
            return Err(tr!("Animated image preview has invalid dimensions"));
        }

        Ok(Self {
            path,
            current_frame: first_frame.handle,
            previous_frame: None,
            generation,
            position: first_frame.position,
            stream_start_position: first_frame.position,
            duration,
            playback,
            is_seeking: false,
            is_finished: false,
            width: first_frame.width,
            height: first_frame.height,
        })
    }

    pub fn path(&self) -> &Path {
        self.path.as_path()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn current_frame_handle(&self) -> &iced_image::Handle {
        &self.current_frame
    }

    pub fn previous_frame_handle(&self) -> Option<&iced_image::Handle> {
        self.previous_frame.as_ref()
    }

    pub fn playback_position(&self) -> Duration {
        self.position
    }

    pub fn stream_start_position(&self) -> Duration {
        self.stream_start_position
    }

    pub fn playback_duration(&self) -> Option<Duration> {
        self.duration
    }

    pub fn is_playing(&self) -> bool {
        self.playback == AnimatedImagePlayback::Animated && !self.is_seeking && !self.is_finished
    }
    pub fn is_seeking(&self) -> bool {
        self.is_seeking
    }

    pub fn accept_frame(&mut self, frame: AnimatedImageFrame) {
        self.previous_frame = Some(self.current_frame.clone());
        self.current_frame = frame.handle;
        self.position = frame.position;
        self.width = frame.width;
        self.height = frame.height;
        self.is_finished = false;
    }

    pub fn seek_to_position(&mut self, position: Duration) {
        let position = self
            .duration
            .map(|duration| position.min(duration))
            .unwrap_or(position);
        self.position = position;
        self.is_seeking = true;
        self.is_finished = false;
    }
    pub fn commit_seek(&mut self, generation: u64) {
        self.generation = generation;
        self.stream_start_position = self.position;
        self.previous_frame = None;
        self.is_seeking = false;
        self.is_finished = false;
    }

    pub fn finish(&mut self) {
        self.is_finished = true;
        if let Some(duration) = self.duration {
            self.position = duration;
        }
    }
}

/// 时长、画布在解码进程里扫块表得到，第一帧也在那里解；动图的帧都不在主程序里解。
pub async fn load_animated_image_preview(
    path: PathBuf,
    generation: u64,
) -> Result<AnimatedImagePreview, String> {
    let pool = DecoderPool::shared();
    let source = SourceFile::open(&path)
        .map_err(|error| format!("could not open animated image preview: {error}"))?;
    let timing = pool.animation_timing(&source).await.map_err(decode_error)?;
    validate_animated_image_frame_decode_budget(timing.canvas.width, timing.canvas.height)?;
    let mut frames = pool
        .animation_frames(&source, Duration::ZERO)
        .await
        .map_err(decode_error)?;
    let first_frame = frames
        .next()
        .await
        .map_err(decode_error)?
        .ok_or_else(|| tr!("Animated image preview has no frames"))?;
    AnimatedImagePreview::new(
        path.clone(),
        AnimatedImageFrame::from_decoded(path, generation, first_frame),
        generation,
        timing.duration_ms.map(Duration::from_millis),
        if timing.animated {
            AnimatedImagePlayback::Animated
        } else {
            AnimatedImagePlayback::Static
        },
    )
}

fn decode_error(error: DecodeError) -> String {
    format!("could not decode animated image preview: {error}")
}

pub fn animated_image_frame_deadline(
    started_at: time::Instant,
    cycle_start_position: Duration,
    frame: &AnimatedImageFrame,
) -> time::Instant {
    started_at + frame.position.saturating_sub(cycle_start_position) + frame.delay
}

impl AnimatedImageFrame {
    fn from_decoded(path: PathBuf, generation: u64, frame: AnimationFrame) -> Self {
        let (width, height) = (frame.pixels.width(), frame.pixels.height());
        Self {
            path,
            generation,
            position: frame.position,
            delay: frame.delay,
            handle: iced_image::Handle::from_rgba(width, height, frame.pixels.into_bytes()),
            width,
            height,
        }
    }
}

fn animated_image_frame_rgba_byte_len(width: u32, height: u32) -> Result<usize, String> {
    let bytes = width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(animated_image_preview_too_many_rgba_bytes_message)?;
    usize::try_from(bytes).map_err(|_| animated_image_preview_too_many_rgba_bytes_message())
}

fn validate_animated_image_frame_decode_budget(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err(tr!("Animated image preview has invalid dimensions"));
    }

    let frame_bytes = animated_image_frame_rgba_byte_len(width, height)?;
    if frame_bytes > ANIMATED_IMAGE_PREVIEW_MAX_RGBA_BYTES {
        return Err(animated_image_preview_too_many_rgba_bytes_message());
    }

    Ok(())
}

fn animated_image_preview_too_many_rgba_bytes_message() -> String {
    tr!(
        "This animation is too large to preview safely: decoded frames are limited to %1",
        crate::formatting::format_file_size(ANIMATED_IMAGE_PREVIEW_MAX_RGBA_BYTES as u64)
    )
}

// 流式订阅：动图帧按播放节拍推送（自 app-ui 订阅桥迁入，逐字节保真；
// 输出统一为 PreviewMessage，宿主经 Subscription::map 包装进各自顶层
// Message）。
pub fn animated_image_preview_subscription(
    path: PathBuf,
    generation: u64,
    start_position: Duration,
) -> Subscription<PreviewMessage> {
    Subscription::run_with(
        AnimatedImagePreviewStream {
            path,
            generation,
            start_position,
        },
        animated_image_preview_stream,
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct AnimatedImagePreviewStream {
    path: PathBuf,
    generation: u64,
    start_position: Duration,
}

fn animated_image_preview_stream(
    stream: &AnimatedImagePreviewStream,
) -> impl Stream<Item = PreviewMessage> + 'static {
    let path = stream.path.clone();
    let generation = stream.generation;
    let start_position = stream.start_position;
    iced::stream::channel(2, async move |mut output| {
        let outcome =
            stream_animated_image_preview(path.clone(), generation, start_position, &mut output)
                .await;
        let message = match outcome {
            Ok(()) => PreviewMessage::AnimatedImagePreviewFinished(path.clone(), generation),
            Err(error) => {
                PreviewMessage::AnimatedImagePreviewFailed(path.clone(), generation, error)
            }
        };
        let _ = output.send(message).await;
        iced::futures::future::pending().await
    })
}

async fn stream_animated_image_preview(
    path: PathBuf,
    generation: u64,
    start_position: Duration,
    output: &mut IcedSender<PreviewMessage>,
) -> Result<(), String> {
    let pool = DecoderPool::shared();
    let source = SourceFile::open(&path)
        .map_err(|error| format!("could not open animated image preview: {error}"))?;
    let mut cycle_start_position = start_position;
    loop {
        // 一遍一遍重新解（帧要按顺序合成，跳不了）；解码进程最多领先一帧，丢掉这个流就停。
        let mut frames = pool
            .animation_frames(&source, cycle_start_position)
            .await
            .map_err(decode_error)?;
        let started_at = time::Instant::now();
        let mut sent_any_frame = false;
        let mut last_frame_deadline = None;
        while let Some(frame) = frames.next().await.map_err(decode_error)? {
            sent_any_frame = true;
            let frame = AnimatedImageFrame::from_decoded(path.clone(), generation, frame);
            let frame_started_at = started_at + frame.position.saturating_sub(cycle_start_position);
            let frame_deadline =
                animated_image_frame_deadline(started_at, cycle_start_position, &frame);

            time::sleep_until(frame_started_at).await;
            output
                .send(PreviewMessage::AnimatedImageFrameLoaded(frame))
                .await
                .map_err(|_| "animated image preview window was closed".to_owned())?;
            last_frame_deadline = Some(frame_deadline);
        }

        if let Some(deadline) = last_frame_deadline {
            time::sleep_until(deadline).await;
        }
        if !sent_any_frame {
            return Ok(());
        }
        cycle_start_position = Duration::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_image_last_frame_deadline_includes_its_delay() {
        let started_at = time::Instant::now();
        let frame = AnimatedImageFrame {
            path: PathBuf::from("/tmp/sample.gif"),
            generation: 1,
            position: Duration::from_millis(40),
            delay: Duration::from_millis(30),
            handle: iced_image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255]),
            width: 1,
            height: 1,
        };

        assert_eq!(
            animated_image_frame_deadline(started_at, Duration::ZERO, &frame),
            started_at + Duration::from_millis(70)
        );
    }

    #[test]
    fn animated_image_preview_accepts_streamed_frame_without_storing_history() {
        let first_frame = AnimatedImageFrame {
            path: PathBuf::from("/tmp/sample.gif"),
            generation: 1,
            position: Duration::ZERO,
            delay: Duration::from_millis(20),
            handle: iced_image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255]),
            width: 1,
            height: 1,
        };
        let second_frame = AnimatedImageFrame {
            path: PathBuf::from("/tmp/sample.gif"),
            generation: 1,
            position: Duration::from_millis(20),
            delay: Duration::from_millis(20),
            handle: iced_image::Handle::from_rgba(1, 1, vec![255, 0, 0, 255]),
            width: 1,
            height: 1,
        };
        let mut preview = AnimatedImagePreview::new(
            PathBuf::from("/tmp/sample.gif"),
            first_frame,
            1,
            Some(Duration::from_millis(40)),
            AnimatedImagePlayback::Animated,
        )
        .expect("animated preview");

        preview.accept_frame(second_frame);

        assert_eq!(preview.playback_position(), Duration::from_millis(20));
        assert!(preview.previous_frame_handle().is_some());
    }

    #[test]
    fn animated_image_preview_seek_consumes_external_stream_generation() {
        let first_frame = AnimatedImageFrame {
            path: PathBuf::from("/tmp/sample.gif"),
            generation: 1,
            position: Duration::ZERO,
            delay: Duration::from_millis(20),
            handle: iced_image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255]),
            width: 1,
            height: 1,
        };
        let mut preview = AnimatedImagePreview::new(
            PathBuf::from("/tmp/sample.gif"),
            first_frame,
            1,
            Some(Duration::from_millis(100)),
            AnimatedImagePlayback::Animated,
        )
        .expect("animated preview");

        preview.seek_to_position(Duration::from_millis(60));
        assert!(!preview.is_playing());

        preview.commit_seek(2);

        assert_eq!(preview.generation(), 2);
        assert_eq!(preview.stream_start_position(), Duration::from_millis(60));
        assert!(preview.is_playing());
    }

    /// 经解码进程：时长、画布、第一帧都对，帧不在主程序里解。
    #[tokio::test]
    async fn a_real_animation_loads_through_the_decoder() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/animation/five-frames.webp");
        let preview = load_animated_image_preview(path, 1)
            .await
            .expect("animated preview");
        assert_eq!((preview.width(), preview.height()), (64, 48));
        assert_eq!(preview.playback_duration(), Some(Duration::from_secs(1)));
        assert!(preview.is_playing());
    }

    #[test]
    fn animated_image_decode_budget_rejects_single_oversized_canvas() {
        let over_budget_width = (ANIMATED_IMAGE_PREVIEW_MAX_RGBA_BYTES / 4 + 1) as u32;

        let error = validate_animated_image_frame_decode_budget(over_budget_width, 1)
            .expect_err("oversized canvas should be rejected before frame decode");

        assert!(error.ends_with("decoded frames are limited to 128.0 MiB"));
    }
}
