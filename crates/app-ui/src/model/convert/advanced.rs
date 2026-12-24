//! 高级页的项：每项存用户选的、打的原样字符串，显示哪些项由目标格式和编码器决定。
//! 只有显示出来的项进请求：换了格式以后藏起来的值留着，但不起作用。

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::ops::RangeInclusive;

use file_core::{
    Carry, ChromaSampling, ColorRange, ColorSpace, ConversionEncoderAvailability,
    ConversionPreview, Crop, Deinterlace, Dimensions, EncodeTuning, ExtraArgs, ExtraArgsError,
    FastStart, FilterStrength, Flip, FrameHandling, ImageCompression, JpegScan, Loudness,
    MediaFacts, OutputLocation, Passes, RateControl, Scaler, ToneMap, TrackChoice,
};

use super::{ConvertInputError, ConvertState, MediaOptions, MediaSection};

mod rows;
pub(crate) use rows::{audio_groups, image_groups, video_groups, AudioGroupTitle};

macro_rules! knobs {
    ($($knob:ident => $key:literal),+ $(,)?) => {
        /// 一项高级设置。
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub(crate) enum Knob { $($knob),+ }

        impl Knob {
            const ALL: &'static [Self] = &[$(Self::$knob),+];

            /// 存进用户配置的键。
            pub(crate) fn key(self) -> &'static str {
                match self { $(Self::$knob => $key),+ }
            }
        }
    };
}

knobs! {
    VideoEncoder => "video_encoder",
    Speed => "speed",
    RateMode => "rate_mode",
    RateValue => "rate_value",
    MaxRate => "max_rate",
    Buffer => "buffer",
    Passes => "passes",
    Profile => "profile",
    Level => "level",
    Tune => "tune",
    PixelFormat => "pixel_format",
    Width => "width",
    Height => "height",
    Scaler => "scaler",
    FrameRate => "frame_rate",
    FrameHandling => "frame_handling",
    KeyframeInterval => "keyframe_interval",
    BFrames => "b_frames",
    ReferenceFrames => "reference_frames",
    Crop => "crop",
    Flip => "flip",
    Deinterlace => "deinterlace",
    Denoise => "denoise",
    Sharpen => "sharpen",
    ColorSpace => "color_space",
    ColorRange => "color_range",
    ToneMap => "tone_map",
    AudioEncoder => "audio_encoder",
    AudioBitrate => "audio_bitrate",
    SampleRate => "sample_rate",
    Channels => "channels",
    Loudness => "loudness",
    Volume => "volume",
    AudioTracks => "audio_tracks",
    SubtitleTracks => "subtitle_tracks",
    Metadata => "metadata",
    Chapters => "chapters",
    FastStart => "faststart",
    Threads => "threads",
    ImageQuality => "image_quality",
    AvifCrf => "avif_crf",
    Compression => "compression",
    Chroma => "chroma",
    JpegScan => "jpeg_scan",
    Dpi => "dpi",
    TrimStart => "trim_start",
    TrimEnd => "trim_end",
    ExtraArgs => "extra_args",
}

impl Knob {
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|knob| knob.key() == key)
    }

    /// 跟着某一个文件走的项：不随“上次的选项”记下来，免得悄悄套到别的文件上。
    fn belongs_to_these_files(self) -> bool {
        matches!(
            self,
            Self::Crop
                | Self::AudioTracks
                | Self::SubtitleTracks
                | Self::TrimStart
                | Self::TrimEnd
                | Self::ExtraArgs
        )
    }
}

/// 用户设过的项；没在里面的就是默认。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AdvancedChoices(BTreeMap<Knob, String>);

impl AdvancedChoices {
    pub(crate) fn set(&mut self, knob: Knob, value: String) {
        if value.is_empty() {
            self.0.remove(&knob);
        } else {
            self.0.insert(knob, value);
        }
    }

    /// 没设时是空串。
    pub(crate) fn get(&self, knob: Knob) -> &str {
        self.0.get(&knob).map_or("", String::as_str)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (Knob, &str)> {
        self.0.iter().map(|(knob, value)| (*knob, value.as_str()))
    }

    pub(crate) fn remembered(&self) -> Self {
        let mut remembered = self.clone();
        remembered
            .0
            .retain(|knob, _| !knob.belongs_to_these_files());
        remembered
    }

    /// 存成预设的部分：截取时间只对眼前这个文件有意义。
    pub(crate) fn for_preset(&self) -> Self {
        let mut kept = self.clone();
        kept.0
            .retain(|knob, _| !matches!(knob, Knob::TrimStart | Knob::TrimEnd));
        kept
    }

    /// 显示出来的项里设过几项。
    pub(crate) fn count_in(&self, groups: &[KnobGroup]) -> usize {
        groups
            .iter()
            .flat_map(|group| &group.rows)
            .filter(|row| row.chosen(self).is_some())
            .count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KnobControl {
    /// （存下的键, 界面上的名字）；“默认”由界面加在最前面。
    Choice(Vec<(&'static str, String)>),
    Text {
        placeholder: String,
    },
    /// 只收这个范围里的整数。
    Number(RangeInclusive<u32>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnobRow {
    pub(crate) knob: Knob,
    pub(crate) label: String,
    pub(crate) caption: Option<String>,
    pub(crate) control: KnobControl,
}

impl KnobRow {
    /// 这一行现在生效的值：下拉里没有的旧值（换过编码器）不算。
    pub(crate) fn chosen<'a>(&self, choices: &'a AdvancedChoices) -> Option<&'a str> {
        let value = choices.get(self.knob);
        let applies = match &self.control {
            KnobControl::Choice(options) => options.iter().any(|(key, _)| *key == value),
            KnobControl::Text { .. } | KnobControl::Number(_) => !value.trim().is_empty(),
        };
        applies.then_some(value)
    }
}

/// 一组是哪一类，界面据此把对话框原有的几行（旋转、声音、截取、照片信息）放进对应的卡片。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KnobGroupKind {
    Encoding,
    Picture,
    Sound,
    Container,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnobGroup {
    pub(crate) kind: KnobGroupKind,
    pub(crate) title: String,
    pub(crate) rows: Vec<KnobRow>,
}

impl ConvertState {
    pub(super) fn reset_advanced(&mut self) {
        if let Some(section) = &mut self.image {
            *section.options.advanced_mut() = Default::default();
        }
        if let Some(section) = &mut self.video {
            *section.options.advanced_mut() = Default::default();
        }
        if let Some(section) = &mut self.audio {
            *section.options.advanced_mut() = Default::default();
        }
    }

    /// 高级页上生效着几项；探测完之前是 0。
    pub(crate) fn advanced_count(&self) -> usize {
        fn count<O: MediaOptions>(
            section: &Option<MediaSection<O>>,
            encoders: &ConversionEncoderAvailability,
        ) -> usize {
            section.as_ref().map_or(0, |section| {
                section
                    .options
                    .advanced()
                    .count_in(&section.options.knob_groups(encoders))
            })
        }
        self.probed_encoders().map_or(0, |encoders| {
            count(&self.image, encoders)
                + count(&self.video, encoders)
                + count(&self.audio, encoders)
        })
    }

    /// 这一项在界面上的名字。
    pub(crate) fn knob_label(&self, knob: Knob) -> String {
        fn groups<O: MediaOptions>(
            section: &Option<MediaSection<O>>,
            encoders: &ConversionEncoderAvailability,
        ) -> Vec<KnobGroup> {
            section
                .as_ref()
                .map_or_else(Vec::new, |section| section.options.knob_groups(encoders))
        }
        let encoders = self
            .probed_encoders()
            .expect("填错的项是照探测到的编码器读出来的");
        [
            groups(&self.image, encoders),
            groups(&self.video, encoders),
            groups(&self.audio, encoders),
        ]
        .into_iter()
        .flatten()
        .flat_map(|group| group.rows)
        .find(|row| row.knob == knob)
        .map(|row| row.label)
        .expect("填错的项正显示着")
    }

    /// 每类第一个文件将要跑的命令；那一类的设置还填错着时没有。
    pub(crate) fn previews(&self) -> Vec<Result<ConversionPreview, String>> {
        fn preview<O: MediaOptions>(
            section: &Option<MediaSection<O>>,
            encoders: &ConversionEncoderAvailability,
            output: &OutputLocation,
            facts: &Option<MediaFacts>,
        ) -> Option<Result<ConversionPreview, String>> {
            let section = section.as_ref()?;
            let settings = section.options.settings(encoders).ok()?;
            let request = settings.request(&section.sources.paths[0], output, encoders);
            Some(
                file_core::preview_conversion(&request, facts.as_ref())
                    .map_err(|error| error.to_string()),
            )
        }
        let (Some(encoders), Ok(output)) = (self.probed_encoders(), self.output_location()) else {
            return Vec::new();
        };
        [
            preview(&self.image, encoders, &output, &None),
            preview(&self.video, encoders, &output, &self.video_facts),
            preview(&self.audio, encoders, &output, &self.audio_facts),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// 把显示着的项读成引擎的参数；手打的值在这里查一次。
pub(super) fn read_tuning(
    groups: &[KnobGroup],
    choices: &AdvancedChoices,
) -> Result<EncodeTuning, ConvertInputError> {
    let mut tuning = EncodeTuning::default();
    let (mut width, mut height) = (None, None);
    let mut rate_mode = None;
    for row in groups.iter().flat_map(|group| &group.rows) {
        let Some(value) = row.chosen(choices) else {
            continue;
        };
        let typed = value.trim();
        let invalid = ConvertInputError::Advanced(row.knob);
        match row.knob {
            Knob::VideoEncoder => {
                tuning.video_encoder = rows::video_encoder_named(value);
            }
            Knob::Speed => tuning.speed = listed(row, value),
            Knob::Profile => tuning.profile = listed(row, value),
            Knob::Level => tuning.level = listed(row, value),
            Knob::Tune => tuning.tune = listed(row, value),
            Knob::PixelFormat => tuning.pixel_format = listed(row, value),
            Knob::RateMode => rate_mode = Some(value),
            // 控制方式排在它的值前面，值那一行只在选了控制方式时才有。
            Knob::RateValue => {
                tuning.rate = Some(match rate_mode.expect("有值就选过控制方式") {
                    "bitrate" => RateControl::AverageKbps(positive(typed).ok_or(invalid)?),
                    "qp" => RateControl::ConstantQuantizer(within(row, typed).ok_or(invalid)?),
                    "quality" => RateControl::ConstantQuality(within(row, typed).ok_or(invalid)?),
                    other => unlisted(other),
                });
            }
            Knob::MaxRate => tuning.max_rate_kbps = Some(positive(typed).ok_or(invalid)?),
            Knob::Buffer => tuning.buffer_kbps = Some(positive(typed).ok_or(invalid)?),
            Knob::Passes => {
                tuning.passes = Some(match value {
                    "two" => Passes::Two,
                    "one" => Passes::One,
                    other => unlisted(other),
                });
            }
            Knob::Width => width = Some(positive(typed).ok_or(invalid)?),
            Knob::Height => height = Some(positive(typed).ok_or(invalid)?),
            Knob::Scaler => {
                tuning.scaler = Some(match value {
                    "neighbor" => Scaler::Neighbor,
                    "bilinear" => Scaler::Bilinear,
                    "bicubic" => Scaler::Bicubic,
                    "area" => Scaler::Area,
                    "spline" => Scaler::Spline,
                    "lanczos" => Scaler::Lanczos,
                    other => unlisted(other),
                });
            }
            Knob::FrameRate => tuning.frame_rate = Some(frame_rate(typed).ok_or(invalid)?),
            Knob::FrameHandling => {
                tuning.frame_handling = Some(match value {
                    "cfr" => FrameHandling::Constant,
                    "vfr" => FrameHandling::Variable,
                    "passthrough" => FrameHandling::Passthrough,
                    "blend" => FrameHandling::Blend,
                    "interpolate" => FrameHandling::Interpolate,
                    other => unlisted(other),
                });
            }
            Knob::KeyframeInterval => {
                tuning.keyframe_interval = Some(typed.parse().map_err(|_| invalid)?);
            }
            Knob::BFrames => tuning.b_frames = Some(within(row, typed).ok_or(invalid)?),
            Knob::ReferenceFrames => {
                tuning.reference_frames = Some(within(row, typed).ok_or(invalid)?);
            }
            Knob::Crop => tuning.crop = Some(crop(typed).ok_or(invalid)?),
            Knob::Flip => {
                tuning.flip = Some(match value {
                    "horizontal" => Flip::Horizontal,
                    "vertical" => Flip::Vertical,
                    other => unlisted(other),
                });
            }
            Knob::Deinterlace => {
                tuning.deinterlace = Some(match value {
                    "yadif" => Deinterlace::Yadif,
                    "bwdif" => Deinterlace::Bwdif,
                    other => unlisted(other),
                });
            }
            Knob::Denoise => tuning.denoise = Some(strength(value)),
            Knob::Sharpen => tuning.sharpen = Some(strength(value)),
            Knob::ColorSpace => {
                tuning.color_space = Some(match value {
                    "bt601" => ColorSpace::Bt601,
                    "bt2020" => ColorSpace::Bt2020,
                    "bt709" => ColorSpace::Bt709,
                    other => unlisted(other),
                });
            }
            Knob::ColorRange => {
                tuning.color_range = Some(match value {
                    "full" => ColorRange::Full,
                    "limited" => ColorRange::Limited,
                    other => unlisted(other),
                });
            }
            Knob::ToneMap => {
                tuning.tone_map = Some(match value {
                    "mobius" => ToneMap::Mobius,
                    "reinhard" => ToneMap::Reinhard,
                    "hable" => ToneMap::Hable,
                    other => unlisted(other),
                });
            }
            Knob::AudioEncoder => tuning.audio_encoder = rows::audio_encoder_named(value),
            Knob::AudioBitrate => {
                tuning.audio_bitrate_kbps = Some(positive(typed).ok_or(invalid)?);
            }
            Knob::SampleRate => tuning.sample_rate = positive(value),
            Knob::Channels => tuning.channels = positive(value),
            Knob::Loudness => {
                tuning.loudness = Some(match value {
                    "broadcast" => Loudness::Broadcast,
                    "loud" => Loudness::Loud,
                    "streaming" => Loudness::Streaming,
                    other => unlisted(other),
                });
            }
            Knob::Volume => {
                let decibels = typed
                    .parse::<i32>()
                    .ok()
                    .filter(|decibels| (-60..=60).contains(decibels))
                    .ok_or(invalid)?;
                tuning.volume_db = Some(decibels);
            }
            Knob::AudioTracks => tuning.audio_tracks = Some(track(value)),
            Knob::SubtitleTracks => tuning.subtitle_tracks = Some(track(value)),
            Knob::Metadata => tuning.metadata = Some(carry(value)),
            Knob::Chapters => tuning.chapters = Some(carry(value)),
            Knob::FastStart => {
                tuning.faststart = Some(match value {
                    "off" => FastStart::Off,
                    "on" => FastStart::On,
                    other => unlisted(other),
                });
            }
            Knob::Threads => tuning.threads = Some(positive(typed).ok_or(invalid)?),
            Knob::ImageQuality => {
                tuning.image_quality = Some(within(row, typed).ok_or(invalid)? as u8);
            }
            Knob::AvifCrf => tuning.avif_crf = Some(within(row, typed).ok_or(invalid)? as u8),
            Knob::Compression => {
                tuning.image_compression = Some(match value {
                    "lossless" => ImageCompression::Lossless,
                    "lossy" => ImageCompression::Lossy,
                    other => unlisted(other),
                });
            }
            Knob::Chroma => {
                tuning.chroma = Some(match value {
                    "444" => ChromaSampling::Full,
                    "422" => ChromaSampling::Half,
                    "420" => ChromaSampling::Quarter,
                    other => unlisted(other),
                });
            }
            Knob::JpegScan => {
                tuning.jpeg_scan = Some(match value {
                    "progressive" => JpegScan::Progressive,
                    "baseline" => JpegScan::Baseline,
                    other => unlisted(other),
                });
            }
            Knob::Dpi => {
                let dpi = typed.parse::<u16>().ok().filter(|dpi| *dpi > 0);
                tuning.dpi = Some(dpi.ok_or(invalid)?);
            }
            // 截取不进参数结构，和对话框原有的截取走同一个字段。
            Knob::TrimStart | Knob::TrimEnd => {}
            Knob::ExtraArgs => {
                tuning.extra_args =
                    ExtraArgs::parse(value).map_err(ConvertInputError::ExtraArgs)?;
            }
        }
    }
    tuning.dimensions = match (width, height) {
        (Some(width), Some(height)) => Some(Dimensions::Exact(width, height)),
        (Some(width), None) => Some(Dimensions::Width(width)),
        (None, Some(height)) => Some(Dimensions::Height(height)),
        (None, None) => None,
    };
    Ok(tuning)
}

/// 下拉里选中的那个键本身（能力表给的静态串）。
fn listed(row: &KnobRow, value: &str) -> Option<&'static str> {
    match &row.control {
        KnobControl::Choice(options) => options
            .iter()
            .find(|(key, _)| *key == value)
            .map(|(key, _)| *key),
        KnobControl::Text { .. } | KnobControl::Number(_) => None,
    }
}

fn positive(text: &str) -> Option<NonZeroU32> {
    text.parse().ok()
}

/// 数字框里打的数，得在它自己的范围里。
fn within(row: &KnobRow, typed: &str) -> Option<u32> {
    match &row.control {
        KnobControl::Number(range) => typed.parse().ok().filter(|number| range.contains(number)),
        KnobControl::Choice(_) | KnobControl::Text { .. } => {
            unreachable!("{:?} 是数字框", row.knob)
        }
    }
}

/// [`KnobRow::chosen`] 只放下拉里有的键进来。
fn unlisted(key: &str) -> ! {
    unreachable!("下拉里没有 {key}")
}

/// `24`、`23.976`、`30000/1001`。
fn frame_rate(text: &str) -> Option<String> {
    let number = |part: &str| {
        part.chars()
            .all(|character| character.is_ascii_digit() || character == '.')
            && part.parse::<f64>().is_ok_and(|value| value > 0.0)
    };
    let valid = match text.split_once('/') {
        Some((top, bottom)) => number(top) && number(bottom),
        None => number(text),
    };
    valid.then(|| text.to_owned())
}

/// `宽:高` 或 `宽:高:左:上`。
fn crop(text: &str) -> Option<Crop> {
    let parts: Vec<&str> = text.split(':').map(str::trim).collect();
    let (width, height, offset) = match parts[..] {
        [width, height] => (width, height, None),
        [width, height, x, y] => (width, height, Some((x.parse().ok()?, y.parse().ok()?))),
        _ => return None,
    };
    Some(Crop {
        width: positive(width)?,
        height: positive(height)?,
        offset,
    })
}

fn strength(value: &str) -> FilterStrength {
    match value {
        "light" => FilterStrength::Light,
        "strong" => FilterStrength::Strong,
        "medium" => FilterStrength::Medium,
        other => unlisted(other),
    }
}

fn track(value: &str) -> TrackChoice {
    match value {
        "all" => TrackChoice::All,
        "none" => TrackChoice::Discard,
        number => TrackChoice::Only(positive(number).unwrap_or_else(|| unlisted(number))),
    }
}

fn carry(value: &str) -> Carry {
    match value {
        "remove" => Carry::Remove,
        "keep" => Carry::Keep,
        other => unlisted(other),
    }
}

/// 附加参数写错时的说法。
pub(crate) fn extra_args_message(error: &ExtraArgsError) -> String {
    match error {
        ExtraArgsError::Unterminated => tr!("Extra arguments: a quote is not closed."),
        ExtraArgsError::StrayWord(word) => tr!(
            "Extra arguments: “%1” does not follow an option. Inputs and outputs cannot be changed.",
            word
        ),
        ExtraArgsError::Forbidden(word) => tr!("Extra arguments: %1 is not allowed.", word),
        ExtraArgsError::MissingValue(word) => tr!("Extra arguments: %1 needs a value.", word),
    }
}
