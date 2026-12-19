use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sandboxed_decoding::protocol::{DecodeBound, ImageFacts};
use sandboxed_decoding::DecoderPool;
use file_core::{CopyProgress, FileKind, ScanOptions};
use iced::futures::channel::mpsc::Sender as IcedSender;
use iced::futures::SinkExt;
use crate::task::Task;
use tokio_util::sync::CancellationToken;

use crate::animated_image_preview::load_animated_image_preview;
use crate::audio_preview::{
    compute_audio_spectrogram, compute_audio_waveform, load_audio_cover, load_audio_lyrics,
    measure_audio_preview_duration, start_audio_preview_at,
};
use crate::original_image_preview::{
    load_original_image_preview, probe_image, PreviewThumbnailStore,
};
use crate::preview::{
    DisplayMetrics, ImageInfo, RemotePreviewCacheFinished, RemotePreviewCacheMessage,
    RemotePreviewCacheProgress, VideoPreviewFrame,
};
use crate::preview_config::{PlaybackSpeed, PreviewExtensionRules};
use crate::preview_loading::{load_file_facts, load_preview};
use crate::preview_message::PreviewMessage;
use crate::remote_preview_cache::{cache_remote_preview_file, RemotePreviewCacheRequest};
use crate::video_preview::{load_video_still, FramePlan, SeekPrecision};

const NETWORK_PREVIEW_CACHE_CHANNEL_SIZE: usize = 16;
const NETWORK_PREVIEW_PROGRESS_UI_INTERVAL: Duration = file_core::PROGRESS_REPORT_INTERVAL;

pub fn preview_command(
    path: PathBuf,
    kind: FileKind,
    rules: PreviewExtensionRules,
    options: ScanOptions,
) -> Task<PreviewMessage> {
    let preview_path = path.clone();
    Task::perform(
        async move { load_preview(path, kind, &rules, options).await },
        move |preview_outcome| PreviewMessage::PreviewLoaded(preview_path.clone(), preview_outcome),
    )
}

pub fn file_facts_command(path: PathBuf, kind: FileKind) -> Task<PreviewMessage> {
    let preview_path = path.clone();
    Task::perform(load_file_facts(path, kind), move |preview_outcome| {
        PreviewMessage::PreviewLoaded(preview_path.clone(), preview_outcome)
    })
}

/// 右侧面板信息区元数据:符号链接本身不展开(与属性窗口一致),
/// 读失败(已删除/无权限)以 Err 回传,信息区降级为占位。
pub fn remote_preview_cache_command(
    source_path: PathBuf,
    generation: u64,
    cache_dir: PathBuf,
    cancel: CancellationToken,
) -> Task<PreviewMessage> {
    let request = RemotePreviewCacheRequest::new(source_path.clone(), cache_dir, cancel);
    Task::stream(iced::stream::channel(
        NETWORK_PREVIEW_CACHE_CHANNEL_SIZE,
        async move |mut output| {
            let outcome =
                download_remote_preview_with_progress(request, generation, &mut output).await;
            let _ = output
                .send(PreviewMessage::RemotePreviewCache(
                    RemotePreviewCacheMessage::Finished(RemotePreviewCacheFinished {
                        source_path,
                        generation,
                        outcome,
                    }),
                ))
                .await;
        },
    ))
}

/// 图片信息层要的文件头信息；读不了的项留空，所以这里不报错。
pub(crate) fn image_info_command(
    path: PathBuf,
    kind: file_core::ImageKind,
) -> Task<PreviewMessage> {
    let read = async move {
        let byte_len = tokio::fs::metadata(&path)
            .await
            .map_or(0, |metadata| metadata.len());
        let facts = match kind {
            file_core::ImageKind::Vector => ImageFacts {
                format: Some("SVG".to_owned()),
                ..Default::default()
            },
            // 解码进程崩了也只是没有这些项。
            file_core::ImageKind::Raster(source) => DecoderPool::shared()
                .picture_facts(&path, source)
                .await
                .unwrap_or_default(),
        };
        ImageInfo {
            path,
            facts,
            byte_len,
        }
    };
    Task::future(read).map(|info| PreviewMessage::ImageInfoLoaded(Arc::new(info)))
}

/// 先量屏幕（原图按屏幕大小解、1:1 要知道缩放倍数），量完再读尺寸：宿主收到尺寸时屏幕一定量好了。
pub fn image_preview_dimensions_command(path: PathBuf, generation: u64) -> Task<PreviewMessage> {
    let image_path = path.clone();
    measure_display_command().then(move |display| {
        let image_path = image_path.clone();
        Task::done(PreviewMessage::PreviewDisplayMeasured(display)).chain(Task::perform(
            probe_image(image_path.clone()),
            move |dimensions| {
                PreviewMessage::ImagePreviewDimensionsLoaded(
                    image_path.clone(),
                    generation,
                    dimensions,
                )
            },
        ))
    })
}

pub fn original_image_preview_command(
    path: PathBuf,
    generation: u64,
    bound: DecodeBound,
    placeholder_handle: Option<iced::widget::image::Handle>,
    cancellation: CancellationToken,
    thumbnail: Option<PreviewThumbnailStore>,
) -> Task<PreviewMessage> {
    let image_path = path.clone();
    Task::perform(
        load_original_image_preview(path, bound, cancellation, placeholder_handle, thumbnail),
        move |outcome| {
            PreviewMessage::OriginalImagePreviewLoaded(image_path.clone(), generation, outcome)
        },
    )
}

async fn download_remote_preview_with_progress(
    request: RemotePreviewCacheRequest,
    generation: u64,
    output: &mut IcedSender<PreviewMessage>,
) -> Result<PathBuf, String> {
    let source_path = request.source_path.clone();
    let (progress_sender, mut progress_receiver) = tokio::sync::mpsc::unbounded_channel();
    let cache = cache_remote_preview_file(request, progress_sender);
    tokio::pin!(cache);
    let mut latest_progress = None;
    let mut last_progress_sent_at = None;

    loop {
        tokio::select! {
            progress = progress_receiver.recv() => {
                if let Some(progress) = progress {
                    latest_progress = Some(progress);
                    let now = Instant::now();
                    if should_send_remote_preview_progress(last_progress_sent_at, now) {
                        if let Some(progress) = latest_progress.take() {
                            send_remote_preview_progress(output, &source_path, generation, progress).await;
                            last_progress_sent_at = Some(now);
                        }
                    }
                }
            }
            outcome = &mut cache => {
                if let Some(progress) = latest_progress.take() {
                    send_remote_preview_progress(output, &source_path, generation, progress).await;
                }
                return outcome;
            }
        }
    }
}

fn should_send_remote_preview_progress(last_sent_at: Option<Instant>, now: Instant) -> bool {
    match last_sent_at {
        Some(last_sent_at) => {
            now.duration_since(last_sent_at) >= NETWORK_PREVIEW_PROGRESS_UI_INTERVAL
        }
        None => true,
    }
}

async fn send_remote_preview_progress(
    output: &mut IcedSender<PreviewMessage>,
    source_path: &Path,
    generation: u64,
    progress: CopyProgress,
) {
    let _ = output
        .send(PreviewMessage::RemotePreviewCache(
            RemotePreviewCacheMessage::Progress(RemotePreviewCacheProgress {
                source_path: source_path.to_path_buf(),
                generation,
                bytes_done: progress.bytes_done,
                bytes_total: progress.bytes_total,
            }),
        ))
        .await;
}

pub fn animated_image_preview_command(path: PathBuf, generation: u64) -> Task<PreviewMessage> {
    let image_path = path.clone();
    Task::perform(
        load_animated_image_preview(path, generation),
        move |preview_outcome| {
            PreviewMessage::AnimatedImagePreviewLoaded(
                image_path.clone(),
                generation,
                preview_outcome,
            )
        },
    )
}

pub(crate) fn start_audio_preview_at_command(
    path: PathBuf,
    position: Duration,
    speed: PlaybackSpeed,
) -> Task<PreviewMessage> {
    let audio_path = path.clone();
    Task::perform(
        start_audio_preview_at(path, 0, position, speed),
        move |playback_outcome| {
            PreviewMessage::AudioPreviewStarted(audio_path.clone(), playback_outcome)
        },
    )
}

pub(crate) fn load_audio_cover_command(
    path: PathBuf,
    embedded_stream: Option<usize>,
) -> Task<PreviewMessage> {
    let audio_path = path.clone();
    Task::future(load_audio_cover(path, embedded_stream)).and_then(move |cover| {
        Task::done(PreviewMessage::AudioPreviewCoverLoaded(
            audio_path.clone(),
            cover,
        ))
    })
}

pub(crate) fn load_audio_lyrics_command(
    path: PathBuf,
    embedded: Option<String>,
) -> Task<PreviewMessage> {
    let audio_path = path.clone();
    Task::future(load_audio_lyrics(path, embedded)).and_then(move |lyrics| {
        Task::done(PreviewMessage::AudioLyricsLoaded(
            audio_path.clone(),
            Arc::new(lyrics),
        ))
    })
}

pub(crate) fn compute_audio_waveform_command(
    path: PathBuf,
    cancel: CancellationToken,
) -> Task<PreviewMessage> {
    let audio_path = path.clone();
    Task::perform(compute_audio_waveform(path, cancel), move |outcome| {
        PreviewMessage::AudioWaveformComputed(audio_path.clone(), outcome)
    })
}

pub(crate) fn compute_audio_spectrogram_command(
    path: PathBuf,
    cancel: CancellationToken,
) -> Task<PreviewMessage> {
    let audio_path = path.clone();
    Task::perform(compute_audio_spectrogram(path, cancel), move |outcome| {
        PreviewMessage::AudioSpectrogramComputed(audio_path.clone(), outcome)
    })
}

pub(crate) fn measure_audio_preview_duration_command(path: PathBuf) -> Task<PreviewMessage> {
    let audio_path = path.clone();
    Task::future(measure_audio_preview_duration(path)).and_then(move |duration| {
        Task::done(PreviewMessage::AudioPreviewDurationMeasured(
            audio_path.clone(),
            duration,
        ))
    })
}

pub fn start_video_preview_audio_command(
    path: PathBuf,
    generation: u64,
    track: usize,
    position: Duration,
    speed: PlaybackSpeed,
) -> Task<PreviewMessage> {
    let video_path = path.clone();
    Task::perform(
        start_audio_preview_at(path, track, position, speed),
        move |audio_outcome| {
            PreviewMessage::VideoPreviewAudioStarted(video_path.clone(), generation, audio_outcome)
        },
    )
}

/// 量屏幕：最近打开的窗口（独立预览窗口还没开时就是主窗口）所在显示器。
fn measure_display_command() -> Task<Option<DisplayMetrics>> {
    crate::task::iced(iced::window::latest()).then(|window| match window {
        Some(window) => crate::task::iced(iced::window::monitor_size(window)).then(move |logical| {
            crate::task::iced(iced::window::scale_factor(window)).map(move |scale_factor| {
                logical.map(|size| DisplayMetrics {
                    pixels: iced::Size::new(
                        (size.width * scale_factor).round() as u32,
                        (size.height * scale_factor).round() as u32,
                    ),
                    scale_factor,
                })
            })
        }),
        None => Task::done(None),
    })
}

/// 只量屏幕、记下来（文档按物理像素渲染页面要缩放倍数，独立预览窗口按它收住尺寸）。宿主在自己的窗口
/// 建好时先量一次，第一次按空格开的窗口就按屏幕开，不会开大了再缩。
pub fn measure_preview_display_command() -> Task<PreviewMessage> {
    measure_display_command().map(PreviewMessage::PreviewDisplayMeasured)
}

pub(crate) fn measure_video_display_command(path: PathBuf) -> Task<PreviewMessage> {
    measure_display_command().map(move |display| {
        PreviewMessage::VideoPreviewDisplayMeasured(
            path.clone(),
            display.map(|display| display.pixels),
        )
    })
}

pub(crate) fn video_still_command(
    path: PathBuf,
    plan: Arc<FramePlan>,
    generation: u64,
    position: Duration,
    precision: SeekPrecision,
) -> Task<PreviewMessage> {
    let video_path = path.clone();
    Task::perform(
        load_video_still(path, plan, position, precision),
        move |outcome| match outcome {
            Ok(picture) => PreviewMessage::VideoPreviewStillLoaded(VideoPreviewFrame {
                path: video_path.clone(),
                generation,
                position,
                picture,
            }),
            Err(error) => PreviewMessage::VideoPreviewStillFailed(
                video_path.clone(),
                generation,
                position,
                error,
            ),
        },
    )
}
