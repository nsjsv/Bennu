//! 高级参数。每一项没设就一个 ffmpeg 参数都不加，输出和只选格式、质量时一样。
//! 取值只能从编码器的能力表里来（见 `encoders`），数值在界面读用户输入时查过，这里往里直接信。

use std::num::NonZeroU32;

mod encoders;
mod extra_args;

pub(super) use encoders::TwoPassSyntax;
pub use encoders::{AudioEncoder, VideoEncoder, VideoEncoderTraits};
pub use extra_args::{ExtraArgs, ExtraArgsError};

/// 码率控制三选一。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateControl {
    /// 恒定质量（CRF；MPEG-4 是 q 值）。
    ConstantQuality(u32),
    ConstantQuantizer(u32),
    AverageKbps(NonZeroU32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passes {
    One,
    Two,
}

/// 指定宽高；只给一边时另一边按比例取偶数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dimensions {
    Width(NonZeroU32),
    Height(NonZeroU32),
    Exact(NonZeroU32, NonZeroU32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scaler {
    Neighbor,
    Bilinear,
    Bicubic,
    Area,
    Lanczos,
    Spline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameHandling {
    Constant,
    Variable,
    Passthrough,
    /// 相邻两帧按比例混合出新帧率。
    Blend,
    /// 运动补偿插帧，很慢。
    Interpolate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crop {
    pub width: NonZeroU32,
    pub height: NonZeroU32,
    /// None = 居中裁。
    pub offset: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flip {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deinterlace {
    Yadif,
    Bwdif,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterStrength {
    Light,
    Medium,
    Strong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorSpace {
    Bt601,
    Bt709,
    Bt2020,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorRange {
    Limited,
    Full,
}

/// HDR 压到 SDR 用的曲线。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToneMap {
    Hable,
    Mobius,
    Reinhard,
}

/// 响度标准化的目标（LUFS）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loudness {
    Broadcast,
    Streaming,
    Loud,
}

/// 音轨、字幕轨取哪些；没设时由 ffmpeg 自己挑一条。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackChoice {
    All,
    /// 第几条，从 1 数。
    Only(NonZeroU32),
    Discard,
}

/// 源文件带的元数据、章节带不带过去。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carry {
    Keep,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastStart {
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromaSampling {
    Quarter,
    Half,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JpegScan {
    Baseline,
    Progressive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageCompression {
    Lossy,
    Lossless,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncodeTuning {
    pub video_encoder: Option<VideoEncoder>,
    /// 编码速度档，取自 [`VideoEncoderTraits::speeds`]。
    pub speed: Option<&'static str>,
    pub rate: Option<RateControl>,
    pub max_rate_kbps: Option<NonZeroU32>,
    pub buffer_kbps: Option<NonZeroU32>,
    pub passes: Option<Passes>,
    pub profile: Option<&'static str>,
    pub level: Option<&'static str>,
    pub tune: Option<&'static str>,
    pub pixel_format: Option<&'static str>,
    pub dimensions: Option<Dimensions>,
    pub scaler: Option<Scaler>,
    /// ffmpeg 认的帧率写法：`24`、`23.976`、`30000/1001`。
    pub frame_rate: Option<String>,
    pub frame_handling: Option<FrameHandling>,
    pub keyframe_interval: Option<u32>,
    pub b_frames: Option<u32>,
    pub reference_frames: Option<u32>,
    pub crop: Option<Crop>,
    pub flip: Option<Flip>,
    pub deinterlace: Option<Deinterlace>,
    pub denoise: Option<FilterStrength>,
    pub sharpen: Option<FilterStrength>,
    pub color_space: Option<ColorSpace>,
    pub color_range: Option<ColorRange>,
    pub tone_map: Option<ToneMap>,
    pub audio_encoder: Option<AudioEncoder>,
    pub audio_bitrate_kbps: Option<NonZeroU32>,
    pub sample_rate: Option<NonZeroU32>,
    pub channels: Option<NonZeroU32>,
    pub loudness: Option<Loudness>,
    pub volume_db: Option<i32>,
    pub audio_tracks: Option<TrackChoice>,
    pub subtitle_tracks: Option<TrackChoice>,
    pub metadata: Option<Carry>,
    pub chapters: Option<Carry>,
    pub faststart: Option<FastStart>,
    pub threads: Option<NonZeroU32>,
    /// JPEG、WebP、JPEG XL 的质量 0-100。
    pub image_quality: Option<u8>,
    /// AVIF 的 CRF 0-63。
    pub avif_crf: Option<u8>,
    pub image_compression: Option<ImageCompression>,
    pub chroma: Option<ChromaSampling>,
    pub jpeg_scan: Option<JpegScan>,
    /// 只写进 JPEG、PNG。
    pub dpi: Option<u16>,
    pub extra_args: ExtraArgs,
}

impl EncodeTuning {
    /// 选定了编码器，或者设了只对那一个编码器有意义的项（速度档、质量值、像素格式……）。
    pub(super) fn is_tied_to_its_encoder(&self) -> bool {
        let sets_a_quality = matches!(
            self.rate,
            Some(RateControl::ConstantQuality(_) | RateControl::ConstantQuantizer(_))
        );
        self.video_encoder.is_some()
            || sets_a_quality
            || self.speed.is_some()
            || self.profile.is_some()
            || self.level.is_some()
            || self.tune.is_some()
            || self.pixel_format.is_some()
    }
}
