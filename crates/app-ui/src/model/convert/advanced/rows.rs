//! 每一类、每个目标格式显示哪些项。

use std::ops::RangeInclusive;

use file_core::{
    AudioEncoder, AudioTargetFormat, ConversionEncoderAvailability, ImageTargetFormat,
    VideoEncoder, VideoTargetFormat,
};

use super::{AdvancedChoices, Knob, KnobControl, KnobGroup, KnobGroupKind, KnobRow};

const VIDEO_ENCODERS: [VideoEncoder; 15] = [
    VideoEncoder::H264Vaapi,
    VideoEncoder::HevcVaapi,
    VideoEncoder::Av1Vaapi,
    VideoEncoder::Vp9Vaapi,
    VideoEncoder::H264Nvenc,
    VideoEncoder::HevcNvenc,
    VideoEncoder::Av1Nvenc,
    VideoEncoder::X264,
    VideoEncoder::X265,
    VideoEncoder::SvtAv1,
    VideoEncoder::AomAv1,
    VideoEncoder::Rav1e,
    VideoEncoder::Vp9,
    VideoEncoder::Mpeg4,
    VideoEncoder::Xvid,
];
const AUDIO_ENCODERS: [AudioEncoder; 12] = [
    AudioEncoder::Aac,
    AudioEncoder::Opus,
    AudioEncoder::Mp3,
    AudioEncoder::Vorbis,
    AudioEncoder::Flac,
    AudioEncoder::Alac,
    AudioEncoder::Ac3,
    AudioEncoder::Pcm16,
    AudioEncoder::Pcm24,
    AudioEncoder::Pcm32,
    AudioEncoder::PcmFloat,
    AudioEncoder::Copy,
];
/// 第几条轨能直接点到多少。
const TRACK_NUMBERS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];

pub(super) fn video_encoder_named(name: &str) -> Option<VideoEncoder> {
    VIDEO_ENCODERS
        .into_iter()
        .find(|encoder| encoder.traits().name == name)
}

pub(super) fn audio_encoder_named(name: &str) -> Option<AudioEncoder> {
    AUDIO_ENCODERS
        .into_iter()
        .find(|encoder| encoder.name() == name)
}

fn choice(knob: Knob, label: String, options: Vec<(&'static str, String)>) -> KnobRow {
    KnobRow {
        knob,
        label,
        caption: None,
        control: KnobControl::Choice(options),
    }
}

/// 选项名就是存下的值（编码器认的那个词）。
fn verbatim(knob: Knob, label: String, values: &[&'static str]) -> KnobRow {
    let options = values
        .iter()
        .map(|value| (*value, (*value).to_owned()))
        .collect();
    choice(knob, label, options)
}

fn typed(knob: Knob, label: String, placeholder: impl Into<String>) -> KnobRow {
    KnobRow {
        knob,
        label,
        caption: None,
        control: KnobControl::Text {
            placeholder: placeholder.into(),
        },
    }
}

fn number(knob: Knob, label: String, range: RangeInclusive<u32>) -> KnobRow {
    KnobRow {
        knob,
        label,
        caption: None,
        control: KnobControl::Number(range),
    }
}

fn captioned(mut row: KnobRow, caption: String) -> KnobRow {
    row.caption = Some(caption);
    row
}

fn group(kind: KnobGroupKind, title: String, rows: Vec<KnobRow>) -> KnobGroup {
    KnobGroup { kind, title, rows }
}

fn pixel_format_label(format: &'static str) -> String {
    let chroma = if format.starts_with("yuv444") {
        "4:4:4"
    } else if format.starts_with("yuv422") {
        "4:2:2"
    } else {
        "4:2:0"
    };
    let depth = if format.ends_with("12le") {
        12
    } else if format.ends_with("10le") {
        10
    } else {
        8
    };
    tr!("%1 %2-bit", chroma, depth)
}

/// 宽高、缩放算法、裁剪、翻转：图片和视频都有的几项。
fn size_rows(scales: bool) -> Vec<KnobRow> {
    let mut rows = vec![
        captioned(
            typed(Knob::Width, tr!("Width"), tr!("px")),
            tr!("Replaces the resize setting; one side alone keeps the proportions"),
        ),
        typed(Knob::Height, tr!("Height"), tr!("px")),
    ];
    if scales {
        rows.push(verbatim(
            Knob::Scaler,
            tr!("Scaling algorithm"),
            &[
                "lanczos", "bicubic", "bilinear", "spline", "area", "neighbor",
            ],
        ));
    }
    rows
}

fn crop_row() -> KnobRow {
    captioned(
        typed(
            Knob::Crop,
            tr!("Crop"),
            tr!("width:height or width:height:x:y"),
        ),
        tr!("Applied before rotating and resizing"),
    )
}

fn flip_row() -> KnobRow {
    choice(
        Knob::Flip,
        tr!("Flip"),
        vec![
            ("horizontal", tr!("Horizontal")),
            ("vertical", tr!("Vertical")),
        ],
    )
}

fn strength_options() -> Vec<(&'static str, String)> {
    vec![
        ("light", tr!("Weak")),
        ("medium", tr!("Medium")),
        ("strong", tr!("Strong")),
    ]
}

fn frame_rate_row() -> KnobRow {
    typed(Knob::FrameRate, tr!("Exact frame rate"), "30000/1001")
}

fn extra_row() -> KnobRow {
    captioned(
        typed(
            Knob::ExtraArgs,
            tr!("Extra ffmpeg arguments"),
            "-tag:v hvc1",
        ),
        tr!("Added before the output file and override the settings above"),
    )
}

fn threads_row() -> KnobRow {
    typed(Knob::Threads, tr!("Threads"), tr!("Automatic"))
}

fn carry_rows() -> [KnobRow; 2] {
    let options = || vec![("keep", tr!("Keep")), ("remove", tr!("Remove"))];
    [
        choice(Knob::Metadata, tr!("Metadata"), options()),
        choice(Knob::Chapters, tr!("Chapters"), options()),
    ]
}

fn faststart_row() -> KnobRow {
    captioned(
        choice(
            Knob::FastStart,
            tr!("Fast start"),
            vec![("on", tr!("On")), ("off", tr!("Off"))],
        ),
        tr!("Puts the index first so playback starts while downloading"),
    )
}

/// 音轨、字幕轨：视频里可以全要，只出声音时只能挑一条。
fn track_options(extra: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
    let numbered = TRACK_NUMBERS
        .iter()
        .map(|number| (*number, tr!("Track %1", number)));
    extra.iter().cloned().chain(numbered).collect()
}

/// 编码器自己这一块：采样率、码率这些看选的是哪个编码器。
fn sound_rows(
    encoders_for_target: &[AudioEncoder],
    choices: &AdvancedChoices,
    encoders: &ConversionEncoderAvailability,
    bitrate_from_size: bool,
) -> Vec<KnobRow> {
    let available: Vec<(&'static str, String)> = encoders_for_target
        .iter()
        .filter(|encoder| **encoder == AudioEncoder::Copy || encoders.contains(encoder.name()))
        .map(|encoder| {
            let label = match encoder {
                AudioEncoder::Copy => tr!("Copy without re-encoding"),
                _ => encoder.name().to_owned(),
            };
            (encoder.name(), label)
        })
        .collect();
    let encoder = audio_encoder_named(choices.get(Knob::AudioEncoder))
        .filter(|encoder| encoders_for_target.contains(encoder))
        .unwrap_or(encoders_for_target[0]);
    let mut rows = Vec::new();
    if available.len() > 1 {
        rows.push(choice(Knob::AudioEncoder, tr!("Audio encoder"), available));
    }
    if encoder == AudioEncoder::Copy {
        return rows;
    }
    if encoder.has_bitrate() && !bitrate_from_size {
        rows.push(typed(Knob::AudioBitrate, tr!("Audio bitrate"), "kbit/s"));
    }
    let rates = encoder
        .sample_rates()
        .iter()
        .map(|rate| (sample_rate_key(*rate), format!("{rate} Hz")))
        .collect();
    rows.push(choice(Knob::SampleRate, tr!("Sample rate"), rates));
    rows.push(choice(
        Knob::Channels,
        tr!("Channel count"),
        vec![
            ("1", tr!("Mono")),
            ("2", tr!("Stereo")),
            ("6", "5.1".to_owned()),
            ("8", "7.1".to_owned()),
        ],
    ));
    rows.push(choice(
        Knob::Loudness,
        tr!("Loudness normalization"),
        vec![
            ("broadcast", "-23 LUFS".to_owned()),
            ("streaming", "-16 LUFS".to_owned()),
            ("loud", "-14 LUFS".to_owned()),
        ],
    ));
    rows.push(typed(Knob::Volume, tr!("Volume change"), "dB"));
    rows
}

fn sample_rate_key(rate: u32) -> &'static str {
    match rate {
        8000 => "8000",
        11025 => "11025",
        12000 => "12000",
        16000 => "16000",
        22050 => "22050",
        24000 => "24000",
        32000 => "32000",
        44100 => "44100",
        48000 => "48000",
        96000 => "96000",
        192000 => "192000",
        _ => unreachable!("every encoder sample rate has a key"),
    }
}

/// 图片目标。
pub(crate) fn image_groups(
    format: ImageTargetFormat,
    by_size: bool,
    choices: &AdvancedChoices,
    encoders: &ConversionEncoderAvailability,
) -> Vec<KnobGroup> {
    use ImageTargetFormat::{Avif, Bmp, Gif, Ico, Jpeg, Jxl, Png, Tiff, Webp};
    let lossless = choices.get(Knob::Compression) == "lossless";
    let quality = || number(Knob::ImageQuality, tr!("Exact quality"), 0..=100);
    let dpi = || typed(Knob::Dpi, "DPI".to_owned(), "300");
    let chroma = || {
        verbatim_chroma(if format == Avif && !encoders.contains("libaom-av1") {
            &["420"]
        } else {
            &["420", "422", "444"]
        })
    };
    let compression = || {
        choice(
            Knob::Compression,
            tr!("Compression"),
            vec![("lossy", tr!("Lossy")), ("lossless", tr!("Lossless"))],
        )
    };

    let mut encoding = Vec::new();
    match format {
        Jpeg => {
            if !by_size {
                encoding.push(quality());
            }
            encoding.push(chroma());
            encoding.push(choice(
                Knob::JpegScan,
                tr!("Scan order"),
                vec![
                    ("baseline", tr!("Baseline")),
                    ("progressive", tr!("Progressive")),
                ],
            ));
            encoding.push(dpi());
        }
        Png => encoding.push(dpi()),
        Webp | Jxl => {
            if !by_size {
                encoding.push(compression());
                if !lossless {
                    encoding.push(quality());
                }
            }
        }
        Avif => {
            if !by_size {
                encoding.push(number(Knob::AvifCrf, "CRF".to_owned(), 0..=63));
            }
            encoding.push(chroma());
        }
        Gif | Tiff | Bmp | Ico => {}
    }

    let ffmpeg = matches!(format, Webp | Jxl | Avif | Gif);
    let mut picture = size_rows(ffmpeg);
    let mut other = Vec::new();
    if ffmpeg {
        if format == Gif {
            picture.push(frame_rate_row());
        }
        picture.push(crop_row());
        picture.push(flip_row());
        other.push(threads_row());
        other.push(extra_row());
    }
    [
        group(KnobGroupKind::Encoding, tr!("Images · Encoding"), encoding),
        group(KnobGroupKind::Picture, tr!("Images · Picture"), picture),
        group(KnobGroupKind::Container, tr!("Images · Other"), other),
    ]
    .into()
}

fn verbatim_chroma(values: &[&'static str]) -> KnobRow {
    let options = values
        .iter()
        .map(|value| {
            let label = match *value {
                "444" => "4:4:4",
                "422" => "4:2:2",
                _ => "4:2:0",
            };
            (*value, label.to_owned())
        })
        .collect();
    choice(Knob::Chroma, tr!("Chroma subsampling"), options)
}

/// 视频目标。
pub(crate) fn video_groups(
    format: VideoTargetFormat,
    by_size: bool,
    keeps_sound: bool,
    choices: &AdvancedChoices,
    encoders: &ConversionEncoderAvailability,
) -> Vec<KnobGroup> {
    if format == VideoTargetFormat::Gif {
        let mut picture = size_rows(true);
        picture.extend([
            frame_rate_row(),
            crop_row(),
            flip_row(),
            deinterlace_row(),
            choice(Knob::Denoise, tr!("Denoise"), strength_options()),
            choice(Knob::Sharpen, tr!("Sharpen"), strength_options()),
        ]);
        return vec![
            group(KnobGroupKind::Picture, tr!("Videos · Picture"), picture),
            group(
                KnobGroupKind::Container,
                tr!("Videos · Other"),
                vec![threads_row(), extra_row()],
            ),
        ];
    }

    let available = encoders.video_encoders(format);
    // 目标格式是照探测结果挑的，至少有一个；一个都没有时整页的值也用不上。
    let Some(&default_encoder) = available.first() else {
        return Vec::new();
    };
    let chosen = video_encoder_named(choices.get(Knob::VideoEncoder))
        .filter(|encoder| available.contains(encoder))
        .unwrap_or(default_encoder);
    let traits = chosen.traits();

    let mut encoding = Vec::new();
    if available.len() > 1 {
        let names = available
            .iter()
            .map(|&encoder| {
                let name = encoder.traits().name;
                let label = if encoders.encodes_on_card(encoder) {
                    tr!("%1 (graphics card)", name)
                } else {
                    name.to_owned()
                };
                (name, label)
            })
            .collect();
        encoding.push(captioned(
            choice(Knob::VideoEncoder, tr!("Encoder"), names),
            tr!("The default is %1", default_encoder.traits().name),
        ));
    }
    if !traits.speeds.is_empty() {
        encoding.push(captioned(
            verbatim(Knob::Speed, tr!("Speed preset"), traits.speeds),
            tr!("Slower gives a smaller file at the same quality"),
        ));
    }
    let mode = choices.get(Knob::RateMode);
    if !by_size {
        let mut modes = Vec::new();
        if traits.constant_quality.is_some() {
            modes.push(("quality", tr!("Constant quality (CRF)")));
        }
        if traits.constant_quantizer.is_some() {
            modes.push(("qp", tr!("Constant quantizer (QP)")));
        }
        modes.push(("bitrate", tr!("Target bitrate")));
        encoding.push(captioned(
            choice(Knob::RateMode, tr!("Rate control"), modes),
            tr!("Replaces the quality setting"),
        ));
        // 换了编码器、这种控制方式没有了时，值那一行也没有。
        encoding.extend(match mode {
            "bitrate" => Some(typed(Knob::RateValue, tr!("Value"), "kbit/s")),
            "qp" => traits
                .constant_quantizer
                .clone()
                .map(|range| number(Knob::RateValue, tr!("Value"), range)),
            _ => traits
                .constant_quality
                .clone()
                .filter(|_| mode == "quality")
                .map(|range| number(Knob::RateValue, tr!("Value"), range)),
        });
    }
    let by_bitrate = by_size || mode == "bitrate";
    if by_bitrate || traits.caps_constant_quality {
        encoding.push(typed(Knob::MaxRate, tr!("Maximum bitrate"), "kbit/s"));
        encoding.push(typed(Knob::Buffer, tr!("Buffer size"), "kbit"));
    }
    if by_bitrate && traits.has_two_passes() {
        encoding.push(choice(
            Knob::Passes,
            tr!("Passes"),
            vec![("one", tr!("One pass")), ("two", tr!("Two passes"))],
        ));
    }
    if !traits.profiles.is_empty() {
        encoding.push(verbatim(
            Knob::Profile,
            "Profile".to_owned(),
            traits.profiles,
        ));
    }
    if !traits.levels.is_empty() {
        encoding.push(verbatim(Knob::Level, "Level".to_owned(), traits.levels));
    }
    if !traits.tunes.is_empty() {
        encoding.push(verbatim(Knob::Tune, "Tune".to_owned(), traits.tunes));
    }
    let pixel_formats = traits
        .pixel_formats
        .iter()
        .map(|format| (*format, pixel_format_label(format)))
        .collect();
    encoding.push(choice(
        Knob::PixelFormat,
        tr!("Pixel format and bit depth"),
        pixel_formats,
    ));

    let handling = choices.get(Knob::FrameHandling);
    let mut picture = size_rows(true);
    if !matches!(handling, "vfr" | "passthrough") {
        picture.push(frame_rate_row());
    }
    picture.push(choice(
        Knob::FrameHandling,
        tr!("Frame timing"),
        vec![
            ("cfr", tr!("Constant frame rate")),
            ("vfr", tr!("Variable frame rate")),
            ("passthrough", tr!("Keep timestamps")),
            ("blend", tr!("Blend frames")),
            ("interpolate", tr!("Motion interpolation")),
        ],
    ));
    picture.push(typed(
        Knob::KeyframeInterval,
        tr!("Keyframe interval"),
        tr!("frames"),
    ));
    if traits.has_b_frames {
        picture.push(number(Knob::BFrames, tr!("B-frames"), 0..=16));
    }
    if traits.has_reference_frames {
        picture.push(number(
            Knob::ReferenceFrames,
            tr!("Reference frames"),
            0..=16,
        ));
    }
    picture.extend([
        crop_row(),
        flip_row(),
        deinterlace_row(),
        choice(Knob::Denoise, tr!("Denoise"), strength_options()),
        choice(Knob::Sharpen, tr!("Sharpen"), strength_options()),
        captioned(
            choice(
                Knob::ColorSpace,
                tr!("Color space"),
                vec![
                    ("bt709", "BT.709".to_owned()),
                    ("bt601", "BT.601".to_owned()),
                    ("bt2020", "BT.2020".to_owned()),
                ],
            ),
            tr!("Colors are converted; HDR sources become SDR"),
        ),
        choice(
            Knob::ColorRange,
            tr!("Color range"),
            vec![("limited", tr!("Limited")), ("full", tr!("Full"))],
        ),
        captioned(
            choice(
                Knob::ToneMap,
                tr!("HDR to SDR"),
                vec![
                    ("hable", "Hable".to_owned()),
                    ("mobius", "Mobius".to_owned()),
                    ("reinhard", "Reinhard".to_owned()),
                ],
            ),
            tr!("For HDR sources only"),
        ),
    ]);

    let mut sound = Vec::new();
    if keeps_sound {
        sound = sound_rows(
            AudioEncoder::track_choices(format),
            choices,
            encoders,
            false,
        );
        sound.push(captioned(
            choice(
                Knob::AudioTracks,
                tr!("Audio tracks"),
                track_options(&[("all", tr!("All"))]),
            ),
            tr!("Once chosen, subtitles are only kept if chosen below"),
        ));
    }

    let mut container = Vec::new();
    if format != VideoTargetFormat::AviMpeg4 {
        container.push(choice(
            Knob::SubtitleTracks,
            tr!("Subtitle tracks"),
            track_options(&[("all", tr!("All")), ("none", tr!("No tracks"))]),
        ));
    }
    container.extend(carry_rows());
    if matches!(
        format,
        VideoTargetFormat::Mp4H264 | VideoTargetFormat::Mp4H265 | VideoTargetFormat::MovH264
    ) {
        container.push(faststart_row());
    }
    container.push(threads_row());
    container.push(extra_row());

    [
        group(KnobGroupKind::Encoding, tr!("Videos · Encoding"), encoding),
        group(KnobGroupKind::Picture, tr!("Videos · Picture"), picture),
        group(KnobGroupKind::Sound, tr!("Videos · Sound"), sound),
        group(
            KnobGroupKind::Container,
            tr!("Videos · Container"),
            container,
        ),
    ]
    .into()
}

fn deinterlace_row() -> KnobRow {
    choice(
        Knob::Deinterlace,
        tr!("Deinterlace"),
        vec![("yadif", "yadif".to_owned()), ("bwdif", "bwdif".to_owned())],
    )
}

/// 只出声音的目标：音频卡片，和视频卡片选了“只要声音”。
pub(crate) fn audio_groups(
    title: AudioGroupTitle,
    format: AudioTargetFormat,
    by_size: bool,
    choices: &AdvancedChoices,
    encoders: &ConversionEncoderAvailability,
) -> Vec<KnobGroup> {
    let mut sound = sound_rows(AudioEncoder::choices(format), choices, encoders, by_size);
    sound.push(choice(
        Knob::AudioTracks,
        tr!("Audio tracks"),
        track_options(&[]),
    ));
    let mut container = Vec::from(carry_rows());
    if format == AudioTargetFormat::M4a {
        container.push(faststart_row());
    }
    container.push(threads_row());
    if title == AudioGroupTitle::Audio {
        container.push(typed(Knob::TrimStart, tr!("Start at"), tr!("Beginning")));
        container.push(typed(Knob::TrimEnd, tr!("End at"), tr!("End")));
    }
    container.push(extra_row());
    let (sound_title, container_title) = match title {
        AudioGroupTitle::Audio => (tr!("Audio · Sound"), tr!("Audio · Container")),
        AudioGroupTitle::VideoSoundOnly => (tr!("Videos · Sound"), tr!("Videos · Container")),
    };
    vec![
        group(KnobGroupKind::Sound, sound_title, sound),
        group(KnobGroupKind::Container, container_title, container),
    ]
}

/// 同样的几项出现在哪张卡片上。视频卡片的截取用它自己原有的那一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AudioGroupTitle {
    Audio,
    VideoSoundOnly,
}
