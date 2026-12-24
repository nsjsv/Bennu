//! 声音：视频里的那条音轨，和只出声音的目标。

use super::super::tuning::{AudioEncoder, Loudness};
use super::super::{
    AudioChannelSpec, AudioTargetFormat, ConversionQualityPreset, ConversionRequest, QualitySpec,
    VideoSound,
};
use super::{ResolvedRate, TRACK_AUDIO_BITRATE_BPS_QUALITY_MODE};
use crate::FileError;

/// 视频里的音轨：去声音、原样复制，或按编码器重编码。
pub(super) fn audio_track_args(
    default_encoder: AudioEncoder,
    request: &ConversionRequest,
    rate: Option<ResolvedRate>,
) -> Vec<String> {
    if request.edits.sound == VideoSound::Remove {
        return vec!["-an".to_owned()];
    }
    let encoder = request.tuning.audio_encoder.unwrap_or(default_encoder);
    let mut args = vec!["-c:a".to_owned(), encoder.name().to_owned()];
    if encoder.has_bitrate() {
        let bps = match (request.tuning.audio_bitrate_kbps, rate) {
            (Some(kbps), _) => u64::from(kbps.get()) * 1000,
            (None, Some(ResolvedRate::Video { audio_bps, .. })) => audio_bps,
            (None, _) => TRACK_AUDIO_BITRATE_BPS_QUALITY_MODE,
        };
        args.push("-b:a".to_owned());
        args.push(format!("{}k", bps / 1000));
    }
    args.extend(sound_processing_args(request));
    args
}

/// 只出声音的目标。
pub(super) fn audio_target_args(
    format: AudioTargetFormat,
    request: &ConversionRequest,
    rate: Option<ResolvedRate>,
) -> Result<Vec<String>, FileError> {
    let encoder = request
        .tuning
        .audio_encoder
        .unwrap_or_else(|| AudioEncoder::choices(format)[0]);
    let mut args = vec![
        "-vn".to_owned(),
        "-c:a".to_owned(),
        encoder.name().to_owned(),
    ];
    if encoder.has_bitrate() {
        match (request.tuning.audio_bitrate_kbps, rate, request.quality) {
            (Some(kbps), ..) => args.extend(["-b:a".to_owned(), format!("{kbps}k")]),
            (None, Some(ResolvedRate::Audio { bps }), _) => {
                args.extend(["-b:a".to_owned(), format!("{}k", bps / 1000)]);
            }
            (None, None, QualitySpec::Preset(preset)) => {
                args.extend(quality_mode_audio_args(encoder, preset));
            }
            _ => {
                return Err(FileError::InvalidInput {
                    path: request.source.clone(),
                    message: "lossy audio output requires a quality preset or target size"
                        .to_owned(),
                })
            }
        }
    }
    args.extend(sound_processing_args(request));
    Ok(args)
}

/// 质量模式的音频档位:码率族按档位取码率,vorbis 用 q 标度,无损无参数。
pub(super) fn quality_mode_audio_args(
    encoder: AudioEncoder,
    preset: ConversionQualityPreset,
) -> Vec<String> {
    use ConversionQualityPreset::{High, Low, Medium};
    let (low, medium, high) = match encoder {
        AudioEncoder::Mp3 => ("128k", "192k", "320k"),
        AudioEncoder::Aac => ("128k", "192k", "256k"),
        AudioEncoder::Opus => ("96k", "128k", "192k"),
        AudioEncoder::Ac3 => ("192k", "384k", "640k"),
        AudioEncoder::Vorbis => ("4", "6", "8"),
        AudioEncoder::Flac
        | AudioEncoder::Alac
        | AudioEncoder::Pcm16
        | AudioEncoder::Pcm24
        | AudioEncoder::Pcm32
        | AudioEncoder::PcmFloat
        | AudioEncoder::Copy => return Vec::new(),
    };
    let value = match preset {
        Low => low,
        Medium => medium,
        High => high,
    };
    let flag = match encoder {
        AudioEncoder::Vorbis => "-q:a",
        _ => "-b:a",
    };
    vec![flag.to_owned(), value.to_owned()]
}

/// 采样率、声道、响度和音量。原样复制时一样都动不了。
fn sound_processing_args(request: &ConversionRequest) -> Vec<String> {
    let tuning = &request.tuning;
    let mut args = Vec::new();
    let mut filters = Vec::new();
    if let Some(loudness) = tuning.loudness {
        let target = match loudness {
            Loudness::Broadcast => -23,
            Loudness::Streaming => -16,
            Loudness::Loud => -14,
        };
        // loudnorm 内部升到 192 kHz，不压回来编码器会照着那个采样率写。
        let sample_rate = tuning.sample_rate.map_or(48_000, |rate| rate.get());
        filters.push(format!(
            "loudnorm=I={target}:TP=-1.5:LRA=11,aresample={sample_rate}"
        ));
    }
    if let Some(volume) = tuning.volume_db {
        filters.push(format!("volume={volume}dB"));
    }
    if !filters.is_empty() {
        args.extend(["-af".to_owned(), filters.join(",")]);
    }
    if let Some(rate) = tuning.sample_rate {
        args.extend(["-ar".to_owned(), rate.to_string()]);
    }
    let channels =
        tuning
            .channels
            .map(|channels| channels.get())
            .or(match request.audio_channels {
                AudioChannelSpec::Mono => Some(1),
                AudioChannelSpec::Keep => None,
            });
    if let Some(channels) = channels {
        args.extend(["-ac".to_owned(), channels.to_string()]);
    }
    args
}
