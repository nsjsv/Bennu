//! 每个编码器认什么：界面照这张表决定显示哪些项、有哪些选项，命令照它写参数名。

use std::ops::RangeInclusive;

use display_renderer::VideoCard;

use super::super::{AudioTargetFormat, VideoTargetFormat};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoEncoder {
    H264Vaapi,
    HevcVaapi,
    Av1Vaapi,
    Vp9Vaapi,
    H264Nvenc,
    HevcNvenc,
    Av1Nvenc,
    X264,
    X265,
    SvtAv1,
    AomAv1,
    Rav1e,
    Vp9,
    Mpeg4,
    Xvid,
}

/// 两遍编码的参数怎么写给编码器。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TwoPassSyntax {
    /// `-pass` 加 `-passlogfile`。
    PassFlags,
    /// 写在 `-x265-params` 里：2026 年以前的 ffmpeg 不把 `-pass` 交给它，两遍会悄悄变成各编各的。
    X265Params,
    /// 没有：ffmpeg 收下 `-pass`，但第一遍的统计是空的，或者跑不了。
    Unsupported,
}

pub struct VideoEncoderTraits {
    pub name: &'static str,
    /// 速度档的参数名和可选值；没有速度档的编码器两者都空。
    pub(crate) speed_flag: &'static str,
    pub speeds: &'static [&'static str],
    /// 不指定速度时照样要带的那一档。
    pub(crate) default_speed: Option<&'static str>,
    /// 按质量档位编码时用的参数名和（低、中、高）取值。
    pub(crate) preset_flag: &'static str,
    pub(crate) preset_values: (u32, u32, u32),
    /// 恒定质量模式还要带的参数（VP9、libaom 要把目标码率清零）。
    pub(crate) constant_quality_extra: &'static [&'static str],
    /// 按码率编还要带的参数。
    pub(crate) bitrate_extra: &'static [&'static str],
    pub constant_quality: Option<RangeInclusive<u32>>,
    /// 没有恒定质量的编码器，档位值就是恒定量化值，写法和 `preset_flag` 那一项一样。
    pub constant_quantizer: Option<RangeInclusive<u32>>,
    pub profiles: &'static [&'static str],
    pub levels: &'static [&'static str],
    pub tunes: &'static [&'static str],
    pub(crate) tune_flag: &'static str,
    pub pixel_formats: &'static [&'static str],
    pub has_b_frames: bool,
    pub has_reference_frames: bool,
    /// 恒定质量时还能不能加码率上限；不能的只在按码率编时才收上限和缓冲。
    pub caps_constant_quality: bool,
    pub(crate) two_pass: TwoPassSyntax,
}

impl VideoEncoderTraits {
    pub fn has_two_passes(&self) -> bool {
        self.two_pass != TwoPassSyntax::Unsupported
    }
}

const X26X_SPEEDS: &[&str] = &[
    "ultrafast",
    "superfast",
    "veryfast",
    "faster",
    "fast",
    "medium",
    "slow",
    "slower",
    "veryslow",
    "placebo",
];
const LEVELS: &[&str] = &[
    "3.0", "3.1", "3.2", "4.0", "4.1", "4.2", "5.0", "5.1", "5.2", "6.0", "6.1", "6.2",
];
/// H.265、VP9 的级别表和 H.264 不一样：没有 3.2、4.2。
const HEVC_VP9_LEVELS: &[&str] = &[
    "3.0", "3.1", "4.0", "4.1", "5.0", "5.1", "5.2", "6.0", "6.1", "6.2",
];
const EIGHT_TEN_BIT: &[&str] = &[
    "yuv420p",
    "yuv422p",
    "yuv444p",
    "yuv420p10le",
    "yuv422p10le",
    "yuv444p10le",
];
const UP_TO_TWELVE_BIT: &[&str] = &[
    "yuv420p",
    "yuv422p",
    "yuv444p",
    "yuv420p10le",
    "yuv422p10le",
    "yuv444p10le",
    "yuv420p12le",
    "yuv422p12le",
    "yuv444p12le",
];

/// VAAPI 的 H.264、H.265 只认不带 `.0` 的整数级别；NVENC 的 H.264 反过来只认「6.0」。
const H264_CARD_LEVELS: &[&str] = &[
    "3", "3.1", "3.2", "4", "4.1", "4.2", "5", "5.1", "5.2", "6", "6.1", "6.2",
];
const HEVC_CARD_LEVELS: &[&str] = &["3", "3.1", "4", "4.1", "5", "5.1", "5.2", "6", "6.1", "6.2"];
const AV1_CARD_LEVELS: &[&str] = &[
    "2.0", "2.1", "3.0", "3.1", "4.0", "4.1", "5.0", "5.1", "5.2", "5.3", "6.0", "6.1", "6.2",
    "6.3",
];
/// 显卡只编 4:2:0；H.264 只有 8 位。
const CARD_EIGHT_BIT: &[&str] = &["nv12"];
const CARD_EIGHT_TEN_BIT: &[&str] = &["nv12", "p010le"];

/// 档位值照画质对齐出来的：同一段片子，和 CPU 编码器同一档的 VMAF 一样高（文件大一到三成）。
const fn vaapi(name: &'static str, preset_values: (u32, u32, u32)) -> VideoEncoderTraits {
    VideoEncoderTraits {
        name,
        speed_flag: "",
        speeds: &[],
        default_speed: None,
        preset_flag: "-qp",
        preset_values,
        constant_quality_extra: &[],
        bitrate_extra: &[],
        constant_quality: None,
        // 0 当作没设。
        constant_quantizer: Some(1..=51),
        profiles: &[],
        levels: &[],
        tunes: &[],
        tune_flag: "",
        pixel_formats: CARD_EIGHT_TEN_BIT,
        has_b_frames: false,
        has_reference_frames: false,
        caps_constant_quality: false,
        two_pass: TwoPassSyntax::Unsupported,
    }
}

static H264_VAAPI: VideoEncoderTraits = VideoEncoderTraits {
    profiles: &["constrained_baseline", "main", "high"],
    levels: H264_CARD_LEVELS,
    pixel_formats: CARD_EIGHT_BIT,
    has_b_frames: true,
    ..vaapi("h264_vaapi", (33, 28, 23))
};

static HEVC_VAAPI: VideoEncoderTraits = VideoEncoderTraits {
    levels: HEVC_CARD_LEVELS,
    has_b_frames: true,
    ..vaapi("hevc_vaapi", (35, 31, 27))
};

static AV1_VAAPI: VideoEncoderTraits = VideoEncoderTraits {
    preset_flag: "-global_quality",
    constant_quality_extra: &["-rc_mode", "CQP"],
    constant_quantizer: Some(1..=255),
    levels: AV1_CARD_LEVELS,
    ..vaapi("av1_vaapi", (135, 105, 80))
};

// 档位值是照 AV1 的估的：对画质的那块卡编不了 VP9。
static VP9_VAAPI: VideoEncoderTraits = VideoEncoderTraits {
    preset_flag: "-global_quality",
    constant_quality_extra: &["-rc_mode", "CQP"],
    constant_quantizer: Some(1..=255),
    ..vaapi("vp9_vaapi", (150, 125, 100))
};

/// 档位值和 VAAPI 的一样照画质对齐出来的。不用 `-cq`：不另设上限时驱动自己按级别封顶（1080p 约 24 Mbps），画面
/// 复杂的怎么调都上不去；把上限抬高，文件又标成最高的级别，很多播放器不放。
const fn nvenc(name: &'static str, preset_values: (u32, u32, u32)) -> VideoEncoderTraits {
    VideoEncoderTraits {
        name,
        speed_flag: "-preset",
        speeds: &["p1", "p2", "p3", "p4", "p5", "p6", "p7"],
        default_speed: Some("p5"),
        preset_flag: "-qp",
        preset_values,
        constant_quality_extra: &["-rc", "constqp"],
        bitrate_extra: &["-rc", "vbr"],
        constant_quality: None,
        constant_quantizer: Some(0..=51),
        profiles: &[],
        levels: &[],
        tunes: &["hq", "ll", "ull"],
        tune_flag: "-tune",
        pixel_formats: CARD_EIGHT_TEN_BIT,
        has_b_frames: true,
        has_reference_frames: false,
        caps_constant_quality: false,
        two_pass: TwoPassSyntax::Unsupported,
    }
}

static H264_NVENC: VideoEncoderTraits = VideoEncoderTraits {
    profiles: &["baseline", "main", "high"],
    levels: LEVELS,
    pixel_formats: CARD_EIGHT_BIT,
    ..nvenc("h264_nvenc", (33, 27, 23))
};

static HEVC_NVENC: VideoEncoderTraits = VideoEncoderTraits {
    levels: HEVC_VP9_LEVELS,
    ..nvenc("hevc_nvenc", (34, 29, 26))
};

static AV1_NVENC: VideoEncoderTraits = VideoEncoderTraits {
    // 0 是无损，它的 AV1 不会。级别不列：固定量化时有的级别它不收。
    constant_quantizer: Some(1..=255),
    ..nvenc("av1_nvenc", (125, 100, 75))
};

static X264: VideoEncoderTraits = VideoEncoderTraits {
    name: "libx264",
    speed_flag: "-preset",
    speeds: X26X_SPEEDS,
    default_speed: Some("medium"),
    preset_flag: "-crf",
    preset_values: (28, 23, 18),
    constant_quality_extra: &[],
    bitrate_extra: &[],
    constant_quality: Some(0..=51),
    constant_quantizer: Some(0..=51),
    profiles: &["baseline", "main", "high", "high10", "high422", "high444"],
    levels: LEVELS,
    tunes: &[
        "film",
        "animation",
        "grain",
        "stillimage",
        "psnr",
        "ssim",
        "fastdecode",
        "zerolatency",
    ],
    tune_flag: "-tune",
    pixel_formats: EIGHT_TEN_BIT,
    has_b_frames: true,
    has_reference_frames: true,
    caps_constant_quality: true,
    two_pass: TwoPassSyntax::PassFlags,
};

static X265: VideoEncoderTraits = VideoEncoderTraits {
    name: "libx265",
    speed_flag: "-preset",
    speeds: X26X_SPEEDS,
    default_speed: Some("medium"),
    preset_flag: "-crf",
    preset_values: (30, 26, 22),
    constant_quality_extra: &[],
    bitrate_extra: &[],
    constant_quality: Some(0..=51),
    constant_quantizer: Some(0..=51),
    profiles: &[
        "main",
        "main10",
        "main12",
        "main422-10",
        "main422-12",
        "main444-8",
        "main444-10",
        "main444-12",
    ],
    levels: HEVC_VP9_LEVELS,
    tunes: &[
        "animation",
        "grain",
        "psnr",
        "ssim",
        "fastdecode",
        "zerolatency",
    ],
    tune_flag: "-tune",
    pixel_formats: UP_TO_TWELVE_BIT,
    has_b_frames: true,
    has_reference_frames: true,
    caps_constant_quality: true,
    two_pass: TwoPassSyntax::X265Params,
};

static SVT_AV1: VideoEncoderTraits = VideoEncoderTraits {
    name: "libsvtav1",
    speed_flag: "-preset",
    speeds: &[
        "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13",
    ],
    default_speed: None,
    preset_flag: "-crf",
    preset_values: (45, 35, 25),
    constant_quality_extra: &[],
    bitrate_extra: &[],
    constant_quality: Some(0..=63),
    constant_quantizer: Some(0..=63),
    profiles: &[],
    levels: &[],
    tunes: &[],
    tune_flag: "-tune",
    pixel_formats: &["yuv420p", "yuv420p10le"],
    has_b_frames: false,
    has_reference_frames: false,
    caps_constant_quality: true,
    two_pass: TwoPassSyntax::PassFlags,
};

static AOM_AV1: VideoEncoderTraits = VideoEncoderTraits {
    name: "libaom-av1",
    speed_flag: "-cpu-used",
    speeds: &["0", "1", "2", "3", "4", "5", "6", "7", "8"],
    default_speed: None,
    preset_flag: "-crf",
    preset_values: (40, 32, 24),
    constant_quality_extra: &["-b:v", "0"],
    bitrate_extra: &[],
    constant_quality: Some(0..=63),
    constant_quantizer: None,
    profiles: &[],
    levels: &[],
    tunes: &["psnr", "ssim"],
    tune_flag: "-tune",
    pixel_formats: UP_TO_TWELVE_BIT,
    has_b_frames: false,
    has_reference_frames: false,
    caps_constant_quality: false,
    two_pass: TwoPassSyntax::PassFlags,
};

static RAV1E: VideoEncoderTraits = VideoEncoderTraits {
    name: "librav1e",
    speed_flag: "-speed",
    speeds: &["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10"],
    default_speed: None,
    preset_flag: "-qp",
    preset_values: (140, 100, 70),
    constant_quality_extra: &[],
    bitrate_extra: &[],
    constant_quality: None,
    constant_quantizer: Some(0..=255),
    profiles: &[],
    levels: &[],
    tunes: &[],
    tune_flag: "-tune",
    pixel_formats: UP_TO_TWELVE_BIT,
    has_b_frames: false,
    has_reference_frames: false,
    caps_constant_quality: false,
    two_pass: TwoPassSyntax::Unsupported,
};

static VP9: VideoEncoderTraits = VideoEncoderTraits {
    name: "libvpx-vp9",
    speed_flag: "-cpu-used",
    speeds: &["0", "1", "2", "3", "4", "5", "6", "7", "8"],
    default_speed: None,
    preset_flag: "-crf",
    preset_values: (35, 31, 27),
    constant_quality_extra: &["-b:v", "0"],
    bitrate_extra: &[],
    constant_quality: Some(0..=63),
    constant_quantizer: None,
    profiles: &[],
    levels: HEVC_VP9_LEVELS,
    tunes: &["default", "screen", "film"],
    tune_flag: "-tune-content",
    pixel_formats: EIGHT_TEN_BIT,
    has_b_frames: false,
    has_reference_frames: false,
    caps_constant_quality: false,
    two_pass: TwoPassSyntax::PassFlags,
};

const fn mpeg4_family(name: &'static str) -> VideoEncoderTraits {
    VideoEncoderTraits {
        name,
        speed_flag: "",
        speeds: &[],
        default_speed: None,
        preset_flag: "-q:v",
        preset_values: (6, 4, 2),
        constant_quality_extra: &[],
        bitrate_extra: &[],
        constant_quality: Some(1..=31),
        constant_quantizer: None,
        profiles: &[],
        levels: &[],
        tunes: &[],
        tune_flag: "-tune",
        pixel_formats: &["yuv420p"],
        has_b_frames: true,
        has_reference_frames: false,
        caps_constant_quality: false,
        two_pass: TwoPassSyntax::PassFlags,
    }
}

static MPEG4: VideoEncoderTraits = mpeg4_family("mpeg4");
static XVID: VideoEncoderTraits = VideoEncoderTraits {
    // 它的两遍要往公共的 /tmp 写临时文件，路径写死在 ffmpeg 里；转换只写得进自己的目录。
    two_pass: TwoPassSyntax::Unsupported,
    ..mpeg4_family("libxvid")
};

const VAAPI_ENCODERS: &[VideoEncoder] = &[
    VideoEncoder::H264Vaapi,
    VideoEncoder::HevcVaapi,
    VideoEncoder::Av1Vaapi,
    VideoEncoder::Vp9Vaapi,
];
const NVENC_ENCODERS: &[VideoEncoder] = &[
    VideoEncoder::H264Nvenc,
    VideoEncoder::HevcNvenc,
    VideoEncoder::Av1Nvenc,
];

impl VideoEncoder {
    /// 能编出这个目标的编码器，先用哪个排在前面：显卡的在前，CPU 的垫底。GIF 走调色板滤镜，一个都没有。
    pub fn choices(format: VideoTargetFormat) -> &'static [Self] {
        match format {
            VideoTargetFormat::Mp4H264 | VideoTargetFormat::MovH264 => {
                &[Self::H264Vaapi, Self::H264Nvenc, Self::X264]
            }
            VideoTargetFormat::Mp4H265 | VideoTargetFormat::MkvH265 => {
                &[Self::HevcVaapi, Self::HevcNvenc, Self::X265]
            }
            VideoTargetFormat::MkvAv1 | VideoTargetFormat::WebmAv1 => &[
                Self::Av1Vaapi,
                Self::Av1Nvenc,
                Self::SvtAv1,
                Self::AomAv1,
                Self::Rav1e,
            ],
            VideoTargetFormat::WebmVp9 => &[Self::Vp9Vaapi, Self::Vp9],
            VideoTargetFormat::AviMpeg4 => &[Self::Mpeg4, Self::Xvid],
            VideoTargetFormat::Gif => &[],
        }
    }

    /// 这种接口的卡可能会编的几种；真会哪几种要在卡上试。
    pub(crate) fn on_card(card: &VideoCard) -> &'static [Self] {
        match card {
            VideoCard::Vaapi { .. } => VAAPI_ENCODERS,
            VideoCard::Cuda { .. } => NVENC_ENCODERS,
        }
    }

    pub(crate) fn needs_a_card(self) -> bool {
        VAAPI_ENCODERS.contains(&self) || NVENC_ENCODERS.contains(&self)
    }

    pub fn traits(self) -> &'static VideoEncoderTraits {
        match self {
            Self::H264Vaapi => &H264_VAAPI,
            Self::HevcVaapi => &HEVC_VAAPI,
            Self::Av1Vaapi => &AV1_VAAPI,
            Self::Vp9Vaapi => &VP9_VAAPI,
            Self::H264Nvenc => &H264_NVENC,
            Self::HevcNvenc => &HEVC_NVENC,
            Self::Av1Nvenc => &AV1_NVENC,
            Self::X264 => &X264,
            Self::X265 => &X265,
            Self::SvtAv1 => &SVT_AV1,
            Self::AomAv1 => &AOM_AV1,
            Self::Rav1e => &RAV1E,
            Self::Vp9 => &VP9,
            Self::Mpeg4 => &MPEG4,
            Self::Xvid => &XVID,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioEncoder {
    Aac,
    Opus,
    Mp3,
    Vorbis,
    Flac,
    Alac,
    Ac3,
    Pcm16,
    Pcm24,
    Pcm32,
    PcmFloat,
    /// 原样搬过去，不重编码。
    Copy,
}

impl AudioEncoder {
    pub fn name(self) -> &'static str {
        match self {
            Self::Aac => "aac",
            Self::Opus => "libopus",
            Self::Mp3 => "libmp3lame",
            Self::Vorbis => "libvorbis",
            Self::Flac => "flac",
            Self::Alac => "alac",
            Self::Ac3 => "ac3",
            Self::Pcm16 => "pcm_s16le",
            Self::Pcm24 => "pcm_s24le",
            Self::Pcm32 => "pcm_s32le",
            Self::PcmFloat => "pcm_f32le",
            Self::Copy => "copy",
        }
    }

    /// 有目标码率可设。
    pub fn has_bitrate(self) -> bool {
        matches!(
            self,
            Self::Aac | Self::Opus | Self::Mp3 | Self::Vorbis | Self::Ac3
        )
    }

    pub fn sample_rates(self) -> &'static [u32] {
        match self {
            Self::Opus => &[8000, 12000, 16000, 24000, 48000],
            Self::Mp3 => &[8000, 11025, 16000, 22050, 32000, 44100, 48000],
            Self::Ac3 => &[32000, 44100, 48000],
            Self::Aac => &[8000, 16000, 22050, 44100, 48000, 96000],
            Self::Copy => &[],
            Self::Vorbis
            | Self::Flac
            | Self::Alac
            | Self::Pcm16
            | Self::Pcm24
            | Self::Pcm32
            | Self::PcmFloat => &[8000, 16000, 22050, 44100, 48000, 96000, 192000],
        }
    }

    /// 只出声音的目标能用的编码器，第一个是不指定时用的。
    pub fn choices(format: AudioTargetFormat) -> &'static [Self] {
        match format {
            AudioTargetFormat::Mp3 => &[Self::Mp3],
            AudioTargetFormat::M4a => &[Self::Aac, Self::Alac],
            AudioTargetFormat::Opus => &[Self::Opus],
            AudioTargetFormat::Ogg => &[Self::Vorbis, Self::Opus, Self::Flac],
            AudioTargetFormat::Flac => &[Self::Flac],
            AudioTargetFormat::Wav => &[Self::Pcm16, Self::Pcm24, Self::Pcm32, Self::PcmFloat],
        }
    }

    /// 视频里那条音轨能用的编码器（容器装得下的），第一个是不指定时用的。
    pub fn track_choices(format: VideoTargetFormat) -> &'static [Self] {
        match format {
            VideoTargetFormat::Mp4H264 | VideoTargetFormat::Mp4H265 => &[
                Self::Aac,
                Self::Mp3,
                Self::Opus,
                Self::Ac3,
                Self::Flac,
                Self::Copy,
            ],
            VideoTargetFormat::MkvH265 | VideoTargetFormat::MkvAv1 => &[
                Self::Aac,
                Self::Opus,
                Self::Mp3,
                Self::Ac3,
                Self::Flac,
                Self::Vorbis,
                Self::Copy,
            ],
            VideoTargetFormat::WebmVp9 | VideoTargetFormat::WebmAv1 => {
                &[Self::Opus, Self::Vorbis, Self::Copy]
            }
            VideoTargetFormat::MovH264 => &[
                Self::Aac,
                Self::Ac3,
                Self::Alac,
                Self::Pcm16,
                Self::Pcm24,
                Self::Copy,
            ],
            VideoTargetFormat::AviMpeg4 => &[Self::Mp3, Self::Ac3, Self::Pcm16, Self::Copy],
            VideoTargetFormat::Gif => &[],
        }
    }
}
