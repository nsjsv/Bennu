//! 音频预览的播放运行时与信息读取，音频文件和视频文件的声音共用。解码全部交给
//! ffmpeg（能解的格式远多于纯 Rust 解码库），`sound_card` 把 PCM 送进声卡。

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::preview_config::PlaybackSpeed;

mod analysis;
mod cover;
mod lyrics;
mod pcm_stream;
mod probe;
mod sound_card;
#[cfg(test)]
pub(crate) mod test_fixtures;

pub(crate) use analysis::{compute_audio_spectrogram, compute_audio_waveform, AudioWaveform};
pub(crate) use cover::load_audio_cover;
pub(crate) use lyrics::{load_audio_lyrics, AudioLyrics, LyricLine};
use pcm_stream::spawn_pcm_stream;
pub(crate) use pcm_stream::{PlaybackExchange, SoundPosition};
pub(crate) use probe::{not_media, positive_number, seconds_field};
pub(crate) use probe::{AudioProbe, AudioProbeError, AudioStreamFacts, AudioTags};
use sound_card::SoundCard;

/// 一个文件一次预览会话的播放：声卡只开一次，播放、暂停、跳转、播完重播都复用；随最后一个克隆释放
/// （声卡关掉 → 音源被丢 → ffmpeg 被杀）。
#[derive(Clone)]
pub struct AudioPreviewRuntime {
    handles: Arc<AudioPreviewHandles>,
}

struct AudioPreviewHandles {
    path: PathBuf,
    /// 第几条音轨；视频换音轨时改它，之后的跳转、循环都用新的。
    track: AtomicUsize,
    /// 之后起的解码流按这个倍速（同音轨）。
    speed: Mutex<PlaybackSpeed>,
    exchange: Arc<PlaybackExchange>,
    card: SoundCard,
}

impl AudioPreviewRuntime {
    pub(crate) fn play(&self) {
        self.handles.card.play();
    }

    pub(crate) fn pause(&self) {
        self.handles.card.pause();
    }

    /// 从 `position` 起换一条新的解码流；不等新流出数据，界面线程不被卡住。
    pub(crate) fn seek_to(&self, position: Duration) -> Result<(), String> {
        let handles = &self.handles;
        let stream = spawn_pcm_stream(
            &handles.path,
            handles.track.load(std::sync::atomic::Ordering::Acquire),
            position,
            self.speed(),
            handles.card.format(),
            Arc::clone(handles.exchange.failure()),
            Arc::clone(handles.exchange.repeat()),
        )
        .map_err(|error| format!("could not start ffmpeg: {error}"))?;
        handles.exchange.replace_stream(stream);
        Ok(())
    }

    pub(crate) fn track(&self) -> usize {
        self.handles
            .track
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// 换到第 `track` 条音轨，从 `position` 接着放；声卡输出不重开。
    pub(crate) fn switch_track(&self, track: usize, position: Duration) -> Result<(), String> {
        self.handles
            .track
            .store(track, std::sync::atomic::Ordering::Release);
        self.seek_to(position)
    }

    pub(crate) fn speed(&self) -> PlaybackSpeed {
        *self
            .handles
            .speed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 只记下倍速，正在放的流不动：调用方接着 `seek_to` 换流（视频还要和画面一起从同一位置开）。
    pub(crate) fn set_speed(&self, speed: PlaybackSpeed) {
        *self
            .handles
            .speed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = speed;
    }

    /// 单曲循环：开着时读线程读完一遍直接从头接上，没有停顿。
    pub(crate) fn set_repeat(&self, repeat: bool) {
        self.handles
            .exchange
            .repeat()
            .store(repeat, std::sync::atomic::Ordering::Release);
    }

    pub(crate) fn set_volume(&self, volume: f32) {
        self.handles.card.set_volume(volume.clamp(0.0, 1.0));
    }

    pub(crate) fn position(&self) -> Duration {
        self.handles
            .exchange
            .sound_position(Instant::now())
            .position
    }

    /// 画面的时钟按它走。
    pub(crate) fn exchange(&self) -> Arc<PlaybackExchange> {
        Arc::clone(&self.handles.exchange)
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.handles.exchange.has_ended(Instant::now())
    }

    /// 播放途中 ffmpeg 自己失败（文件后半段损坏、网络挂载断开等）时的说明，读一次就清掉。
    pub(crate) fn take_failure(&self) -> Option<String> {
        self.handles.exchange.failure().take()
    }
}

impl fmt::Debug for AudioPreviewRuntime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("AudioPreviewRuntime").finish()
    }
}

pub(crate) async fn probe_audio_preview(path: PathBuf) -> Result<AudioProbe, AudioProbeError> {
    tokio::task::spawn_blocking(move || probe::probe_audio_blocking(&path))
        .await
        .map_err(|error| AudioProbeError::Failed(format!("could not inspect audio: {error}")))?
}

/// ffprobe 只能估时长时的补救：读完整个文件拿准确值，拿不到就是 `None`。
pub(crate) async fn measure_audio_preview_duration(path: PathBuf) -> Option<Duration> {
    tokio::task::spawn_blocking(move || probe::measure_audio_duration_blocking(&path))
        .await
        .ok()
        .flatten()
}

pub(crate) async fn start_audio_preview_at(
    path: PathBuf,
    track: usize,
    position: Duration,
    speed: PlaybackSpeed,
) -> Result<AudioPreviewRuntime, String> {
    tokio::task::spawn_blocking(move || start_audio_preview_blocking(path, track, position, speed))
        .await
        .map_err(|error| format!("could not start audio preview: {error}"))?
}

fn start_audio_preview_blocking(
    path: PathBuf,
    track: usize,
    position: Duration,
    speed: PlaybackSpeed,
) -> Result<AudioPreviewRuntime, String> {
    let exchange = Arc::new(PlaybackExchange::new());
    let card = SoundCard::open(&exchange)?;
    let mut stream = spawn_pcm_stream(
        &path,
        track,
        position,
        speed,
        card.format(),
        Arc::clone(exchange.failure()),
        Arc::clone(exchange.repeat()),
    )
    .map_err(|error| format!("could not start ffmpeg: {error}"))?;
    stream.wait_for_audio(exchange.failure())?;
    exchange.replace_stream(stream);
    card.play();

    Ok(AudioPreviewRuntime {
        handles: Arc::new(AudioPreviewHandles {
            path,
            track: AtomicUsize::new(track),
            speed: Mutex::new(speed),
            exchange,
            card,
        }),
    })
}
