use std::time::Duration;

use super::edits::ffmpeg_seconds;
use super::{
    AudioTargetFormat, ConversionQualityPreset, ConversionRequest, ConversionTarget,
    ImageTargetFormat, QualitySpec, TrimRange, VideoSound, VideoTargetFormat,
};
use crate::FileError;

mod audio;
mod commands;
mod preview;
mod video;

pub(super) use commands::{
    audio_command, gif_command, image_command, needs_two_passes, video_commands, ImageEncode,
    VideoEncode,
};
pub use preview::{preview_conversion, ConversionPreview};
pub(super) use video::{card_probe_args, picture_routes, PictureRoute};

/// 视频体积模式中给视频流码率的下限:低于此值画质不可用,直接钳制并让达标判定失败。
pub(super) const MIN_VIDEO_BITRATE_BPS: u64 = 50_000;
/// 码率估算预留的容器开销比例(千分之九百八十,即扣 2%)。
const CONTAINER_OVERHEAD_PERMILLE: u64 = 980;
/// 质量模式下视频音轨码率;体积模式下压到 96k 给视频流让空间。
pub(super) const TRACK_AUDIO_BITRATE_BPS_QUALITY_MODE: u64 = 128_000;
pub(super) const TRACK_AUDIO_BITRATE_BPS_TARGET_MODE: u64 = 96_000;

/// MP3 可用码率档(降序);体积模式选择不超过估算值的最大档。
const MP3_BITRATE_STEPS_BPS: [u64; 11] = [
    320_000, 256_000, 224_000, 192_000, 160_000, 128_000, 112_000, 96_000, 80_000, 64_000, 32_000,
];

/// 图片 ffmpeg 编码的可调参数;quality 型与 AVIF 的参数体积方向相反,由调用方处理二分方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ImageEncodingParameter {
    /// -quality 类参数(libwebp -quality、libjxl -q:v),0-100,越大体积越大。
    EncoderQuality(u8),
    /// AV1 的 -crf,0-63,越大体积越小。
    AvifCrf(u32),
}

impl ImageEncodingParameter {
    pub(super) fn search_bounds(self) -> (u32, u32) {
        match self {
            Self::EncoderQuality(_) => (0, 100),
            Self::AvifCrf(_) => (0, 63),
        }
    }

    /// 二分中点换算成具体参数。
    pub(super) fn with_scalar(self, value: u32) -> Self {
        match self {
            Self::EncoderQuality(_) => Self::EncoderQuality(value.clamp(0, 100) as u8),
            Self::AvifCrf(_) => Self::AvifCrf(value.min(63)),
        }
    }

    /// quality 型参数体积单调递增,二分满足后向上找;crf 型相反。
    pub(super) fn is_quality_direction(self) -> bool {
        matches!(self, Self::EncoderQuality(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResolvedRate {
    Video { video_bps: u64, audio_bps: u64 },
    Audio { bps: u64 },
}

/// JPEG、WebP、JPEG XL 共用的 0-100 质量档。
pub(super) fn lossy_image_preset_quality(preset: ConversionQualityPreset) -> u8 {
    match preset {
        ConversionQualityPreset::Low => 60,
        ConversionQualityPreset::Medium => 80,
        ConversionQualityPreset::High => 95,
    }
}

pub(super) fn avif_preset_crf(preset: ConversionQualityPreset) -> u32 {
    match preset {
        ConversionQualityPreset::Low => 45,
        ConversionQualityPreset::Medium => 35,
        ConversionQualityPreset::High => 25,
    }
}

/// 体积模式 → 码率估算;视频按时长均摊,音频选可用码率档。
pub(super) fn resolve_targeted_rate(
    request: &ConversionRequest,
    duration: Option<Duration>,
) -> Result<Option<ResolvedRate>, FileError> {
    let QualitySpec::TargetBytes(target_bytes) = request.quality else {
        return Ok(None);
    };
    let duration = duration.ok_or_else(|| FileError::Convert {
        path: request.source.clone(),
        message: "target size mode requires a readable media duration".to_owned(),
    })?;
    if duration.is_zero() {
        return Err(FileError::Convert {
            path: request.source.clone(),
            message: "media duration is zero; cannot estimate a bitrate".to_owned(),
        });
    }

    match request.target {
        // GIF 调色板编码没有码率语义,校验层已拒绝目标体积组合。
        ConversionTarget::Video(VideoTargetFormat::Gif) => Ok(None),
        ConversionTarget::Video(_) => {
            // 去掉声音时预算全给画面。
            let audio_bps = match request.edits.sound {
                VideoSound::Keep => request
                    .tuning
                    .audio_bitrate_kbps
                    .map_or(TRACK_AUDIO_BITRATE_BPS_TARGET_MODE, |kbps| {
                        u64::from(kbps.get()) * 1000
                    }),
                VideoSound::Remove => 0,
            };
            let video_bps = bitrate_budget_bps(target_bytes, duration).saturating_sub(audio_bps);
            Ok(Some(ResolvedRate::Video {
                video_bps: video_bps.max(MIN_VIDEO_BITRATE_BPS),
                audio_bps,
            }))
        }
        ConversionTarget::Audio(AudioTargetFormat::Mp3) => {
            let budget_bps = bitrate_budget_bps(target_bytes, duration);
            let bps = MP3_BITRATE_STEPS_BPS
                .iter()
                .copied()
                .find(|step| *step <= budget_bps)
                .unwrap_or(*MP3_BITRATE_STEPS_BPS.last().expect("non-empty steps"));
            Ok(Some(ResolvedRate::Audio { bps }))
        }
        ConversionTarget::Audio(AudioTargetFormat::Opus) => {
            let budget_bps = bitrate_budget_bps(target_bytes, duration).min(256_000);
            Ok(Some(ResolvedRate::Audio {
                bps: budget_bps.max(6_000),
            }))
        }
        ConversionTarget::Audio(AudioTargetFormat::M4a) => {
            let budget_bps = bitrate_budget_bps(target_bytes, duration).clamp(16_000, 320_000);
            Ok(Some(ResolvedRate::Audio { bps: budget_bps }))
        }
        ConversionTarget::Audio(AudioTargetFormat::Ogg) => {
            let budget_bps = bitrate_budget_bps(target_bytes, duration).max(24_000);
            Ok(Some(ResolvedRate::Audio { bps: budget_bps }))
        }
        // FLAC/WAV 是无损目标,校验层已拒绝目标体积组合。
        ConversionTarget::Audio(AudioTargetFormat::Flac | AudioTargetFormat::Wav) => Ok(None),
        ConversionTarget::Image(_) => Ok(None),
    }
}

/// 按档位（或高级里指定的值）编这张图时用的参数。
pub(super) fn image_parameter(
    request: &ConversionRequest,
    format: ImageTargetFormat,
    preset: ConversionQualityPreset,
) -> ImageEncodingParameter {
    match format {
        ImageTargetFormat::Avif => ImageEncodingParameter::AvifCrf(
            request
                .tuning
                .avif_crf
                .map_or_else(|| avif_preset_crf(preset), u32::from),
        ),
        _ => ImageEncodingParameter::EncoderQuality(
            request
                .tuning
                .image_quality
                .unwrap_or_else(|| lossy_image_preset_quality(preset)),
        ),
    }
}

/// 目标字节 → 总码率预算(扣 2% 容器开销):bits*980/millis。
fn bitrate_budget_bps(target_bytes: u64, duration: Duration) -> u64 {
    let millis = duration.as_millis().max(1);
    ((u128::from(target_bytes) * 8 * u128::from(CONTAINER_OVERHEAD_PERMILLE)) / millis) as u64
}

fn input_args(request: &ConversionRequest) -> Vec<String> {
    let mut args = overwrite_args();
    args.extend(source_args(request));
    args
}

fn overwrite_args() -> Vec<String> {
    vec!["-y".to_owned(), "-nostdin".to_owned()]
}

/// 输入端:截取起点放在 -i 前,转码时输入端定位又快又准。
fn source_args(request: &ConversionRequest) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(start) = request.edits.trim.start {
        args.push("-ss".to_owned());
        args.push(ffmpeg_seconds(start));
    }
    args.push("-i".to_owned());
    args.push(request.source.to_string_lossy().into_owned());
    args
}

/// 截取终点换成输出端时长 -t;不用输入端 -to,老 ffmpeg 不认。
pub(super) fn trim_length_args(trim: TrimRange) -> Vec<String> {
    match trim.end {
        Some(end) => vec![
            "-t".to_owned(),
            ffmpeg_seconds(end.saturating_sub(trim.start.unwrap_or_default())),
        ],
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
