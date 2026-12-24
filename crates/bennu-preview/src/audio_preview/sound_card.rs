//! 声卡：开一路输出，它每要一块采样就从音源取，顺便记下这一块什么时候真正放出来。缓冲、混音、蓝牙耳机都有延迟，画面
//! 要跟着听到的走，不是跟着交出去的走。
//!
//! 直接用 cpal：套在它上面的播放库把「什么时候放出来」藏起来了，剩下的音量和暂停就是下面几行。

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, FromSample, SampleFormat, SizedSample, StreamConfig, StreamError};

use super::pcm_stream::{FfmpegPcmSource, PcmFormat, PlaybackExchange};

/// 音源最多两个声道：更多声道的由 ffmpeg 下混。
const MOST_CHANNELS: u16 = 2;

pub(super) struct SoundCard {
    format: PcmFormat,
    knobs: Arc<Knobs>,
    /// 放掉它声音就停、设备就关。
    _stream: cpal::Stream,
}

impl SoundCard {
    /// 打开输出，开着但没有声音：等 [`PlaybackExchange::replace_stream`] 换上流。
    pub(super) fn open(exchange: &Arc<PlaybackExchange>) -> Result<Self, String> {
        let host = cpal::default_host();
        let default = host
            .default_output_device()
            .ok_or_else(|| "there is no audio output device".to_owned())?;
        open_on(&default, exchange).or_else(|error| {
            // 默认输出开不了（没有声音服务、没配好）：找一块开得了的声卡。
            host.output_devices()
                .map_err(|error| format!("could not list audio outputs: {error}"))?
                .filter(is_real)
                .find_map(|device| open_on(&device, exchange).ok())
                .ok_or(error)
        })
    }

    /// ffmpeg 直接出这个格式，声音只重采样一次。
    pub(super) fn format(&self) -> PcmFormat {
        self.format
    }

    pub(super) fn play(&self) {
        self.knobs.playing.store(true, Ordering::Release);
    }

    pub(super) fn pause(&self) {
        self.knobs.playing.store(false, Ordering::Release);
    }

    pub(super) fn set_volume(&self, volume: f32) {
        self.knobs.volume.store(volume.to_bits(), Ordering::Release);
    }
}

/// 界面拧、声卡线程看。
struct Knobs {
    playing: AtomicBool,
    /// 0..=1 的 f32。
    volume: AtomicU32,
}

/// 「null」收下声音就扔，开得了但听不到。
fn is_real(device: &cpal::Device) -> bool {
    device
        .description()
        .is_ok_and(|description| description.driver().is_some_and(|driver| driver != "null"))
}

fn open_on(device: &cpal::Device, exchange: &Arc<PlaybackExchange>) -> Result<SoundCard, String> {
    let supported = device
        .default_output_config()
        .map_err(|error| format!("could not read the audio output's format: {error}"))?;
    let config = StreamConfig {
        buffer_size: BufferSize::Fixed(block_frames(supported.sample_rate())),
        ..supported.config()
    };
    match supported.sample_format() {
        SampleFormat::F32 => open_as::<f32>(device, &config, exchange),
        SampleFormat::F64 => open_as::<f64>(device, &config, exchange),
        SampleFormat::I8 => open_as::<i8>(device, &config, exchange),
        SampleFormat::I16 => open_as::<i16>(device, &config, exchange),
        SampleFormat::I24 => open_as::<cpal::I24>(device, &config, exchange),
        SampleFormat::I32 => open_as::<i32>(device, &config, exchange),
        SampleFormat::U8 => open_as::<u8>(device, &config, exchange),
        SampleFormat::U16 => open_as::<u16>(device, &config, exchange),
        SampleFormat::U24 => open_as::<cpal::U24>(device, &config, exchange),
        SampleFormat::U32 => open_as::<u32>(device, &config, exchange),
        other => Err(format!("the audio output wants {other} samples")),
    }
}

/// 一块约 43 毫秒（48 kHz 是 2048 帧），声卡那边压两块：再短，机器一忙声音就断。
fn block_frames(sample_rate: u32) -> u32 {
    (sample_rate / 20).next_power_of_two() / 2
}

fn open_as<T: SizedSample + FromSample<f32> + Send + 'static>(
    device: &cpal::Device,
    config: &StreamConfig,
    exchange: &Arc<PlaybackExchange>,
) -> Result<SoundCard, String> {
    let format = PcmFormat {
        channels: config.channels.min(MOST_CHANNELS),
        sample_rate: config.sample_rate,
    };
    let knobs = Arc::new(Knobs {
        playing: AtomicBool::new(false),
        volume: AtomicU32::new(1.0_f32.to_bits()),
    });
    let mut filler = Filler {
        source: FfmpegPcmSource::new(Arc::clone(exchange), format),
        knobs: Arc::clone(&knobs),
        gain: 0.0,
    };
    let channels = usize::from(config.channels);
    let failure = Arc::clone(exchange.failure());
    let stream = device
        .build_output_stream::<T, _, _>(
            config,
            move |block, info| {
                let asked_at = Instant::now();
                let timing = info.timestamp();
                let ahead = timing
                    .playback
                    .duration_since(&timing.callback)
                    .expect("放出来不会早于声卡来要");
                filler.fill(block, channels, asked_at + ahead);
            },
            move |error| match error {
                StreamError::DeviceNotAvailable | StreamError::StreamInvalidated => {
                    failure.record(error.to_string());
                }
                // 断一下就接上的：声音里听得到，不用停。
                StreamError::BufferUnderrun | StreamError::BackendSpecific { .. } => {
                    eprintln!("audio output: {error}");
                }
            },
            None,
        )
        .map_err(|error| format!("could not open the audio output: {error}"))?;
    stream
        .play()
        .map_err(|error| format!("could not start the audio output: {error}"))?;
    Ok(SoundCard {
        format,
        knobs,
        _stream: stream,
    })
}

/// 声卡线程上的那一半：填满它要的每一块。
struct Filler {
    source: FfmpegPcmSource,
    knobs: Arc<Knobs>,
    /// 上一块末尾的音量；暂停就是 0。
    gain: f32,
}

impl Filler {
    /// 填满一块，它的第一帧在 `heard_at` 放出来。音量、暂停在这一块里匀着变过去：一下子变会「啪」一声。
    fn fill<T: SizedSample + FromSample<f32>>(
        &mut self,
        block: &mut [T],
        channels: usize,
        heard_at: Instant,
    ) {
        block.fill(T::EQUILIBRIUM);
        let playing = self.knobs.playing.load(Ordering::Acquire);
        if !playing && self.gain == 0.0 {
            return;
        }
        let target = if playing {
            f32::from_bits(self.knobs.volume.load(Ordering::Acquire))
        } else {
            0.0
        };
        let step = (target - self.gain) / (block.len() / channels) as f32;
        self.source.take_replacement(heard_at);
        let mut sounding = 0;
        for (index, frame) in block.chunks_exact_mut(channels).enumerate() {
            self.gain += step;
            // 没有数据（解码还没跟上、放完了）：这一帧留着静音。
            let Some(samples) = self.source.next_frame() else {
                continue;
            };
            for (played, sample) in frame.iter_mut().zip(samples) {
                *played = T::from_sample(sample * self.gain);
            }
            sounding = index + 1;
        }
        self.gain = target;
        if sounding > 0 {
            let length = Duration::from_secs_f64(sounding as f64 / self.source.sample_rate());
            self.source.report(heard_at + length);
        }
    }
}

#[cfg(test)]
#[path = "sound_card_tests.rs"]
mod tests;
