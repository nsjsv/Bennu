#![allow(
    clippy::disallowed_methods,
    reason = "测试只解自己造的、自己产出的文件"
)]
// 高级参数真跑一遍 ffmpeg：拼出来的参数 ffmpeg 认、效果落到了输出上。
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::Command;

use file_core::{
    convert_file_with_controls, preview_conversion, AudioChannelSpec, AudioEncoder,
    AudioTargetFormat, Carry, ChromaSampling, ColorRange, ColorSpace,
    ConversionEncoderAvailability, ConversionPreview, ConversionQualityPreset, ConversionRequest,
    ConversionTarget, Crop, Deinterlace, Dimensions, EncodeTuning, ExtraArgs,
    FileOperationControls, FilterStrength, Flip, FrameHandling, ImageCompression,
    ImageTargetFormat, JpegScan, Loudness, MediaEdits, OutputLocation, Passes, PhotoMetadata,
    QualitySpec, RateControl, ResizeSpec, Scaler, ToneMap, TrackChoice, VideoEncoder,
    VideoTargetFormat,
};
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

fn number(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("non-zero")
}

fn run(args: &[&str], output: &Path) {
    let status = Command::new("ffmpeg")
        .args(["-y", "-v", "error"])
        .args(args)
        .arg(output)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "generate {output:?}");
}

/// 2 秒带声音的小片。
fn clip(directory: &Path, name: &str) -> PathBuf {
    let path = directory.join(name);
    run(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=2:size=320x240:rate=15",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-shortest",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-metadata",
            "title=source title",
        ],
        &path,
    );
    path
}

/// ffprobe 读出的 `键=值` 行。
fn probe(path: &Path, streams: &str, entries: &str) -> String {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", streams, "-show_entries"])
        .arg(entries)
        .args(["-of", "default=noprint_wrappers=1"])
        .arg(path)
        .output()
        .expect("spawn ffprobe");
    String::from_utf8(output.stdout).expect("utf8")
}

fn request(source: &Path, target: ConversionTarget, tuning: EncodeTuning) -> ConversionRequest {
    ConversionRequest {
        source: source.to_path_buf(),
        target,
        quality: match target {
            ConversionTarget::Image(ImageTargetFormat::Png)
            | ConversionTarget::Audio(AudioTargetFormat::Flac | AudioTargetFormat::Wav) => {
                QualitySpec::Lossless
            }
            _ => QualitySpec::Preset(ConversionQualityPreset::Medium),
        },
        resize: ResizeSpec::Keep,
        fps_override: None,
        audio_channels: AudioChannelSpec::Keep,
        edits: MediaEdits::default(),
        photo_metadata: PhotoMetadata::Strip,
        output: OutputLocation::BesideSource,
        tuning,
        encoders: ConversionEncoderAvailability::unavailable(),
    }
}

/// 这台机器的编码器：有能编的显卡就带上，默认会用它。
async fn encoders() -> &'static ConversionEncoderAvailability {
    static ENCODERS: OnceCell<ConversionEncoderAvailability> = OnceCell::const_new();
    ENCODERS
        .get_or_init(file_core::available_conversion_encoders)
        .await
}

async fn convert(mut request: ConversionRequest) -> PathBuf {
    request.encoders = encoders().await.clone();
    let shown = format!("{:?}", request.tuning);
    let controls = FileOperationControls::running(CancellationToken::new());
    convert_file_with_controls(request, &controls)
        .await
        .unwrap_or_else(|error| panic!("{error}\n{shown}"))
        .output
}

const MP4: ConversionTarget = ConversionTarget::Video(VideoTargetFormat::Mp4H264);

#[tokio::test]
async fn constant_quality_crop_and_extra_arguments_reach_the_output() {
    let directory = tempfile::tempdir().expect("tempdir");
    let source = clip(directory.path(), "clip.mkv");
    let tuned = |crf| EncodeTuning {
        video_encoder: Some(VideoEncoder::X264),
        rate: Some(RateControl::ConstantQuality(crf)),
        crop: Some(Crop {
            width: number(160),
            height: number(120),
            offset: Some((8, 8)),
        }),
        extra_args: ExtraArgs::parse("-metadata title='two words' -an").expect("extra"),
        ..EncodeTuning::default()
    };
    let fine = convert(request(&source, MP4, tuned(10))).await;
    let coarse = convert(request(&source, MP4, tuned(45))).await;
    let size = |path: &Path| std::fs::metadata(path).expect("output").len();
    assert!(size(&fine) > 2 * size(&coarse), "crf changes the size");
    let video = probe(&fine, "v:0", "stream=width,height:format_tags=title");
    assert!(video.contains("width=160\nheight=120"), "{video}");
    assert!(video.contains("title=two words"), "{video}");
    assert_eq!(probe(&fine, "a", "stream=index"), "", "-an drops the sound");
}

#[tokio::test]
async fn two_pass_encodes_run_for_every_encoder_and_leave_no_log_behind() {
    let directory = tempfile::tempdir().expect("tempdir");
    let source = clip(directory.path(), "clip.mkv");
    let encoders = encoders().await;
    for format in [
        VideoTargetFormat::Mp4H264,
        VideoTargetFormat::Mp4H265,
        VideoTargetFormat::MkvAv1,
        VideoTargetFormat::WebmVp9,
        VideoTargetFormat::AviMpeg4,
    ] {
        for encoder in encoders.video_encoders(format) {
            if !encoder.traits().has_two_passes() {
                continue;
            }
            let tuning = EncodeTuning {
                video_encoder: Some(encoder),
                // 最快档：这里只验证两遍跑得通。
                speed: match encoder {
                    VideoEncoder::X264 | VideoEncoder::X265 => Some("ultrafast"),
                    VideoEncoder::SvtAv1 => Some("13"),
                    VideoEncoder::AomAv1 | VideoEncoder::Vp9 => Some("8"),
                    _ => None,
                },
                rate: Some(RateControl::AverageKbps(number(200))),
                passes: Some(Passes::Two),
                ..EncodeTuning::default()
            };
            let mut request = request(&source, ConversionTarget::Video(format), tuning);
            request.encoders = encoders.clone();
            let ConversionPreview::Commands(commands) =
                preview_conversion(&request, None).expect("preview")
            else {
                panic!("commands");
            };
            assert_eq!(commands.len(), 2, "{encoder:?}");
            for (number, command) in ["1", "2"].into_iter().zip(&commands) {
                let written = match encoder {
                    VideoEncoder::X265 => format!("pass={number}:stats="),
                    _ => format!("-pass {number}"),
                };
                assert!(command.contains(&written), "{command}");
            }
            let output = convert(request).await;
            assert!(std::fs::metadata(&output).expect("output").len() > 1000);
        }
    }
    let leftovers: Vec<_> = std::fs::read_dir(directory.path())
        .expect("list")
        .map(|entry| entry.expect("entry").file_name())
        .filter(|name| name.to_string_lossy().contains("pass"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// 能力表里列出的每个选项值 ffmpeg 都认。
#[tokio::test]
async fn every_listed_encoder_option_is_accepted_by_ffmpeg() {
    let directory = tempfile::tempdir().expect("tempdir");
    let source = directory.path().join("tiny.mkv");
    run(
        &[
            "-f",
            "lavfi",
            "-i",
            // 显卡的 H.265 编码器收的最小是 130×128。
            "testsrc2=duration=0.2:size=192x160:rate=10",
            "-pix_fmt",
            "yuv420p",
        ],
        &source,
    );
    let encoders = encoders().await;
    let formats = [
        VideoTargetFormat::Mp4H264,
        VideoTargetFormat::MkvH265,
        VideoTargetFormat::MkvAv1,
        VideoTargetFormat::WebmVp9,
        VideoTargetFormat::AviMpeg4,
    ];
    for format in formats {
        for encoder in encoders.video_encoders(format) {
            let traits = encoder.traits();
            let base = EncodeTuning {
                video_encoder: Some(encoder),
                ..EncodeTuning::default()
            };
            let mut variants = Vec::new();
            for &speed in traits.speeds {
                // 最慢的几档一张图都要很久。
                if matches!(speed, "placebo" | "0" | "1" | "2") {
                    continue;
                }
                variants.push(EncodeTuning {
                    speed: Some(speed),
                    ..base.clone()
                });
            }
            variants.extend(traits.tunes.iter().map(|&tune| EncodeTuning {
                tune: Some(tune),
                ..base.clone()
            }));
            variants.extend(traits.levels.iter().map(|&level| EncodeTuning {
                level: Some(level),
                ..base.clone()
            }));
            variants.extend(traits.pixel_formats.iter().map(|&format| EncodeTuning {
                pixel_format: Some(format),
                ..base.clone()
            }));
            variants.extend(traits.profiles.iter().map(|&profile| EncodeTuning {
                profile: Some(profile),
                pixel_format: Some(match profile {
                    "high10" | "main10" => "yuv420p10le",
                    "high422" => "yuv422p",
                    "high444" | "main444-8" => "yuv444p",
                    "main444-10" => "yuv444p10le",
                    "main12" => "yuv420p12le",
                    "main422-10" => "yuv422p10le",
                    "main422-12" => "yuv422p12le",
                    "main444-12" => "yuv444p12le",
                    _ => "yuv420p",
                }),
                ..base.clone()
            }));
            variants.extend(traits.constant_quality.clone().map(|range| EncodeTuning {
                rate: Some(RateControl::ConstantQuality(*range.end())),
                ..base.clone()
            }));
            variants.extend(traits.constant_quantizer.clone().map(|range| EncodeTuning {
                rate: Some(RateControl::ConstantQuantizer(*range.end())),
                ..base.clone()
            }));
            variants.push(EncodeTuning {
                keyframe_interval: Some(30),
                b_frames: traits.has_b_frames.then_some(2),
                reference_frames: traits.has_reference_frames.then_some(2),
                max_rate_kbps: traits.caps_constant_quality.then(|| number(500)),
                buffer_kbps: traits.caps_constant_quality.then(|| number(1000)),
                rate: traits
                    .constant_quality
                    .is_some()
                    .then_some(RateControl::ConstantQuality(20)),
                threads: Some(number(2)),
                ..base.clone()
            });
            for tuning in variants {
                let request = request(&source, ConversionTarget::Video(format), tuning);
                let output = convert(request).await;
                std::fs::remove_file(output).expect("remove");
            }
        }
    }
}

#[tokio::test]
async fn picture_filters_frame_rate_and_color_settings_run_together() {
    let directory = tempfile::tempdir().expect("tempdir");
    let source = clip(directory.path(), "clip.mkv");
    for handling in [
        FrameHandling::Constant,
        FrameHandling::Variable,
        FrameHandling::Blend,
        FrameHandling::Interpolate,
    ] {
        let tuning = EncodeTuning {
            dimensions: Some(Dimensions::Width(number(200))),
            scaler: Some(Scaler::Spline),
            frame_rate: Some("30000/1001".to_owned()),
            frame_handling: Some(handling),
            deinterlace: Some(Deinterlace::Bwdif),
            flip: Some(Flip::Horizontal),
            denoise: Some(FilterStrength::Medium),
            sharpen: Some(FilterStrength::Light),
            color_space: Some(ColorSpace::Bt709),
            color_range: Some(ColorRange::Limited),
            ..EncodeTuning::default()
        };
        let output = convert(request(&source, MP4, tuning)).await;
        let video = probe(
            &output,
            "v:0",
            "stream=width,height,r_frame_rate,color_space,color_transfer,color_range",
        );
        assert!(video.contains("width=200\nheight=150"), "{video}");
        assert!(video.contains("color_space=bt709"), "{video}");
        assert!(video.contains("color_transfer=bt709"), "{video}");
        assert!(video.contains("color_range=tv"), "{video}");
        // 可变帧率照源的时间戳走，不按指定的帧率。
        let follows_the_rate = video.contains("30000/1001");
        assert_eq!(
            follows_the_rate,
            handling != FrameHandling::Variable,
            "{handling:?} {video}"
        );
    }
    let tuning = EncodeTuning {
        frame_handling: Some(FrameHandling::Passthrough),
        tone_map: Some(ToneMap::Hable),
        ..EncodeTuning::default()
    };
    // 普通片子没有亮度信息，映射照样要跑得通。
    let hdr = directory.path().join("hdr.mkv");
    run(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=0.5:size=128x128:rate=10",
            "-vf",
            "format=yuv420p10le,\
             setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc",
            "-c:v",
            "libx265",
        ],
        &hdr,
    );
    let output = convert(request(&hdr, MP4, tuning)).await;
    let video = probe(&output, "v:0", "stream=color_transfer,pix_fmt");
    assert!(video.contains("color_transfer=bt709"), "{video}");
    assert!(video.contains("pix_fmt=yuv420p"), "{video}");
    let gif = EncodeTuning {
        crop: Some(Crop {
            width: number(100),
            height: number(100),
            offset: None,
        }),
        frame_rate: Some("5".to_owned()),
        flip: Some(Flip::Vertical),
        ..EncodeTuning::default()
    };
    let output = convert(request(
        &source,
        ConversionTarget::Video(VideoTargetFormat::Gif),
        gif,
    ))
    .await;
    assert!(probe(&output, "v:0", "stream=width").contains("width=100"));
}

/// 一整块颜色的片子按 `space` 换算后，照输出自己写的标记还原成 RGB。
async fn color_after_converting(source: &Path, space: ColorSpace) -> ([u8; 3], String) {
    let tuning = EncodeTuning {
        color_space: Some(space),
        ..EncodeTuning::default()
    };
    let target = ConversionTarget::Video(VideoTargetFormat::MkvH265);
    let output = convert(request(source, target, tuning)).await;
    let tags = probe(
        &output,
        "v:0",
        "stream=color_space,color_transfer,color_primaries",
    );
    let picture = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&output)
        .args(["-vf", "zscale=m=gbr:p=bt709:t=bt709:r=pc,format=gbrp"])
        .args(["-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
        .output()
        .expect("spawn ffmpeg")
        .stdout;
    std::fs::remove_file(output).expect("remove");
    let middle = picture.len() / 2 / 3 * 3;
    let pixel = picture[middle..middle + 3].try_into().expect("a pixel");
    (pixel, tags)
}

/// 换到哪种色彩空间，按它自己的标记看都还是原来那个颜色：只改标记不换算的话会偏色。
#[tokio::test]
async fn colors_look_the_same_after_moving_to_another_color_space() {
    let directory = tempfile::tempdir().expect("tempdir");
    let block = |name: &str, filter: &str, output: &[&str]| {
        let path = directory.path().join(name);
        let picture = "color=0xb43c50:size=192x160:rate=10:duration=0.3";
        let mut args = vec!["-f", "lavfi", "-i", picture, "-vf", filter];
        args.extend(output);
        run(&args, &path);
        path
    };
    let lossless = ["-c:v", "ffv1"];
    let tagged = block(
        "tagged.mkv",
        "format=gbrp,setparams=color_primaries=bt709:color_trc=bt709,\
         zscale=m=bt709:r=tv,format=yuv444p",
        &lossless,
    );
    // 小画面什么都没写：按标清的惯例，是 BT.601。
    let untagged = block(
        "untagged.mkv",
        "format=gbrp,setparams=color_primaries=bt709:color_trc=bt709,\
         zscale=m=smpte170m:p=smpte170m:t=smpte170m:r=tv,format=yuv444p,\
         setparams=colorspace=unknown:color_primaries=unknown:color_trc=unknown",
        &lossless,
    );
    for source in [&tagged, &untagged] {
        for (space, expected) in [
            (ColorSpace::Bt601, "color_space=smpte170m"),
            (ColorSpace::Bt709, "color_space=bt709"),
            (ColorSpace::Bt2020, "color_space=bt2020nc"),
        ] {
            let (pixel, tags) = color_after_converting(source, space).await;
            assert!(tags.contains(expected), "{source:?} {tags}");
            for (channel, original) in pixel.into_iter().zip([0xb4, 0x3c, 0x50]) {
                assert!(
                    channel.abs_diff(original) <= 6,
                    "{source:?} {space:?} {pixel:?}"
                );
            }
        }
    }
}

/// HDR 的源换成 SDR 的色彩空间时先压亮度：不压的话 100 尼特以上全成一片白。
#[tokio::test]
async fn bright_parts_of_an_hdr_source_keep_their_shades_in_an_sdr_color_space() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut shades = Vec::new();
    // PQ 里约 170 和 420 尼特的灰。
    for (name, code) in [("dim.mkv", 560), ("bright.mkv", 640)] {
        let path = directory.path().join(name);
        let filter = format!(
            "format=yuv420p10le,geq=lum={code}:cb=512:cr=512,\
             setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv"
        );
        run(
            &[
                "-f",
                "lavfi",
                "-i",
                "color=gray:size=192x160:rate=10:duration=0.3",
                "-vf",
                &filter,
                "-c:v",
                "libx265",
            ],
            &path,
        );
        let (pixel, tags) = color_after_converting(&path, ColorSpace::Bt709).await;
        assert!(tags.contains("color_transfer=bt709"), "{tags}");
        shades.push(pixel[1]);
    }
    assert!(
        shades[0] + 10 < shades[1] && shades[1] < 255,
        "{shades:?} should stay apart and below white"
    );
}

/// 有能编 H.265 的显卡时，什么样的源、开了什么滤镜都在显卡上编，画面的方向、大小、位深不变样；没有就在 CPU 上编。
#[tokio::test]
async fn every_kind_of_source_is_encoded_where_the_default_encoder_runs() {
    let directory = tempfile::tempdir().expect("tempdir");
    let generated = |name: &str, filter: &str, output: &[&str]| {
        let path = directory.path().join(name);
        let picture = "testsrc2=duration=0.5:size=322x242:rate=10";
        let mut args = vec!["-f", "lavfi", "-i", picture, "-vf", filter];
        args.extend(output);
        run(&args, &path);
        path
    };
    let plain = generated("plain.mp4", "format=yuv420p", &[]);
    let rotated = directory.path().join("rotated.mp4");
    run(
        &[
            "-display_rotation",
            "90",
            "-i",
            plain.to_str().expect("path"),
            "-c",
            "copy",
        ],
        &rotated,
    );
    let ten_bit = generated("ten.mkv", "format=yuv420p10le", &["-c:v", "libx265"]);
    // 显卡解不了的编码、收不了的色度，由 CPU 解、换好了再传。
    let undecodable = generated("full.mkv", "format=yuv444p", &["-c:v", "ffv1"]);
    let sharpened = EncodeTuning {
        sharpen: Some(FilterStrength::Light),
        ..EncodeTuning::default()
    };
    let recolored = EncodeTuning {
        color_space: Some(ColorSpace::Bt601),
        color_range: Some(ColorRange::Full),
        ..EncodeTuning::default()
    };
    let untouched = EncodeTuning::default();
    let expected_encoder = encoders().await.video_encoders(VideoTargetFormat::MkvH265)[0]
        .traits()
        .name;
    for (source, tuning, width, height, pixel_format) in [
        (&plain, &untouched, 322, 242, "yuv420p"),
        (&plain, &sharpened, 322, 242, "yuv420p"),
        (&plain, &recolored, 322, 242, "yuvj420p"),
        (&rotated, &untouched, 242, 322, "yuv420p"),
        (&ten_bit, &untouched, 322, 242, "yuv420p10le"),
        (&undecodable, &untouched, 322, 242, "yuv4"),
    ] {
        let target = ConversionTarget::Video(VideoTargetFormat::MkvH265);
        let output = convert(request(source, target, tuning.clone())).await;
        let video = probe(
            &output,
            "v:0",
            "stream=width,height,pix_fmt:stream_tags=encoder:stream_side_data=rotation",
        );
        for expected in [
            format!("width={width}\nheight={height}"),
            format!("pix_fmt={pixel_format}"),
            expected_encoder.to_owned(),
        ] {
            assert!(video.contains(&expected), "{source:?} {expected} {video}");
        }
        assert!(!video.contains("rotation"), "{source:?} {video}");
    }
}

#[tokio::test]
async fn audio_settings_tracks_and_source_metadata_apply() {
    let directory = tempfile::tempdir().expect("tempdir");
    let subtitle = directory.path().join("lines.srt");
    std::fs::write(&subtitle, "1\n00:00:00,100 --> 00:00:01,000\nhello\n").expect("srt");
    let source = directory.path().join("tracks.mkv");
    run(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=1:size=128x128:rate=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:duration=1",
            "-i",
            subtitle.to_str().expect("path"),
            "-map",
            "0",
            "-map",
            "1",
            "-map",
            "2",
            "-map",
            "3",
            "-metadata",
            "title=source title",
        ],
        &source,
    );
    let processed = EncodeTuning {
        audio_bitrate_kbps: Some(number(96)),
        sample_rate: Some(number(44_100)),
        channels: Some(number(2)),
        loudness: Some(Loudness::Streaming),
        volume_db: Some(-3),
        audio_tracks: Some(TrackChoice::All),
        subtitle_tracks: Some(TrackChoice::All),
        metadata: Some(Carry::Remove),
        chapters: Some(Carry::Remove),
        ..EncodeTuning::default()
    };
    for format in [
        VideoTargetFormat::Mp4H264,
        VideoTargetFormat::MkvH265,
        VideoTargetFormat::WebmVp9,
    ] {
        let tuning = EncodeTuning {
            // Opus 不收 44.1 kHz。
            sample_rate: (format != VideoTargetFormat::WebmVp9).then(|| number(44_100)),
            ..processed.clone()
        };
        let output = convert(request(&source, ConversionTarget::Video(format), tuning)).await;
        let sound = probe(&output, "a", "stream=channels");
        assert_eq!(sound.matches("channels=2").count(), 2, "{format:?} {sound}");
        assert!(!probe(&output, "s", "stream=codec_name").is_empty());
        assert!(!probe(&output, "v", "format_tags=title").contains("source title"));
    }
    let second_only = EncodeTuning {
        audio_tracks: Some(TrackChoice::Only(number(2))),
        subtitle_tracks: Some(TrackChoice::Discard),
        ..EncodeTuning::default()
    };
    let output = convert(request(&source, MP4, second_only)).await;
    assert_eq!(probe(&output, "a", "stream=index").lines().count(), 1);
    assert_eq!(probe(&output, "s", "stream=index"), "");

    for format in [
        VideoTargetFormat::Mp4H264,
        VideoTargetFormat::MkvH265,
        VideoTargetFormat::WebmVp9,
        VideoTargetFormat::MovH264,
        VideoTargetFormat::AviMpeg4,
    ] {
        for &encoder in AudioEncoder::track_choices(format) {
            // 原样复制要容器装得下源编码（这里是 Vorbis 之外的默认编码）。
            if encoder == AudioEncoder::Copy {
                continue;
            }
            let tuning = EncodeTuning {
                audio_encoder: Some(encoder),
                ..EncodeTuning::default()
            };
            let output = convert(request(&source, ConversionTarget::Video(format), tuning)).await;
            std::fs::remove_file(output).expect("remove");
        }
    }
    for format in [
        AudioTargetFormat::Mp3,
        AudioTargetFormat::M4a,
        AudioTargetFormat::Opus,
        AudioTargetFormat::Ogg,
        AudioTargetFormat::Flac,
        AudioTargetFormat::Wav,
    ] {
        for &encoder in AudioEncoder::choices(format) {
            for &sample_rate in encoder.sample_rates() {
                let tuning = EncodeTuning {
                    audio_encoder: Some(encoder),
                    sample_rate: Some(number(sample_rate)),
                    // MP3 低采样率装不下高码率，让编码器自己收。
                    audio_tracks: Some(TrackChoice::Only(number(1))),
                    ..EncodeTuning::default()
                };
                let target = ConversionTarget::Audio(format);
                let output = convert(request(&source, target, tuning)).await;
                std::fs::remove_file(output).expect("remove");
            }
        }
    }
}

#[tokio::test]
async fn picture_settings_shape_the_encoded_image() {
    let directory = tempfile::tempdir().expect("tempdir");
    let source = directory.path().join("photo.png");
    image::RgbImage::from_fn(96, 64, |x, y| image::Rgb([x as u8 * 2, y as u8 * 3, 90]))
        .save(&source)
        .expect("png");
    let jpeg = ConversionTarget::Image(ImageTargetFormat::Jpeg);
    let tuning = EncodeTuning {
        chroma: Some(ChromaSampling::Full),
        jpeg_scan: Some(JpegScan::Progressive),
        dpi: Some(300),
        image_quality: Some(90),
        dimensions: Some(Dimensions::Height(number(32))),
        ..EncodeTuning::default()
    };
    let output = convert(request(&source, jpeg, tuning)).await;
    let bytes = std::fs::read(&output).expect("jpeg");
    // SOF2 = 渐进式；JFIF 头里单位 1（英寸）和横竖密度 300。
    assert!(bytes.windows(2).any(|marker| marker == [0xFF, 0xC2]));
    assert!(bytes.windows(5).any(|density| density == [1, 1, 44, 1, 44]));
    assert!(probe(&output, "v:0", "stream=width,height,pix_fmt").contains("width=48"));
    assert!(probe(&output, "v:0", "stream=pix_fmt").contains("444"));

    let png = ConversionTarget::Image(ImageTargetFormat::Png);
    let tuning = EncodeTuning {
        dpi: Some(300),
        ..EncodeTuning::default()
    };
    let output = convert(request(&source, png, tuning)).await;
    let bytes = std::fs::read(&output).expect("png");
    assert!(bytes.windows(4).any(|chunk| chunk == b"pHYs"));
    image::open(&output).expect("still a png");

    let encoders = encoders().await;
    let webp = ConversionTarget::Image(ImageTargetFormat::Webp);
    if encoders.supports_lossy_image(ImageTargetFormat::Webp) {
        let tuning = EncodeTuning {
            image_compression: Some(ImageCompression::Lossless),
            ..EncodeTuning::default()
        };
        let output = convert(request(&source, webp, tuning)).await;
        let decoded = image::open(&output).expect("webp").to_rgb8();
        assert_eq!(decoded, image::open(&source).expect("png").to_rgb8());
    }
    if encoders.supports_lossy_image(ImageTargetFormat::Jxl) {
        let tuning = EncodeTuning {
            image_compression: Some(ImageCompression::Lossless),
            ..EncodeTuning::default()
        };
        let jxl = ConversionTarget::Image(ImageTargetFormat::Jxl);
        convert(request(&source, jxl, tuning)).await;
    }
    if encoders.supports_lossy_image(ImageTargetFormat::Avif) {
        let tuning = EncodeTuning {
            chroma: Some(ChromaSampling::Full),
            avif_crf: Some(20),
            ..EncodeTuning::default()
        };
        let avif = ConversionTarget::Image(ImageTargetFormat::Avif);
        let output = convert(request(&source, avif, tuning)).await;
        assert!(probe(&output, "v:0", "stream=pix_fmt").contains("yuv444p"));
    }
}

#[test]
fn the_preview_names_targets_that_need_a_duration_or_skip_ffmpeg() {
    let encoders = ConversionEncoderAvailability::from_encoder_names(["libx264", "aac"]);
    let source = Path::new("/videos/my clip.mkv");
    let with_encoders = |target| ConversionRequest {
        encoders: encoders.clone(),
        ..request(source, target, EncodeTuning::default())
    };
    let mut sized = with_encoders(MP4);
    sized.quality = QualitySpec::TargetBytes(1 << 20);
    assert_eq!(
        preview_conversion(&sized, None).expect("preview"),
        ConversionPreview::NeedsDuration
    );
    let jpeg = with_encoders(ConversionTarget::Image(ImageTargetFormat::Jpeg));
    assert_eq!(
        preview_conversion(&jpeg, None).expect("preview"),
        ConversionPreview::BuiltInEncoder
    );
    let ConversionPreview::Commands(commands) =
        preview_conversion(&with_encoders(MP4), None).expect("preview")
    else {
        panic!("commands");
    };
    assert!(
        commands[0].starts_with("ffmpeg -y -nostdin -i '/videos/my clip.mkv' -c:v libx264"),
        "{}",
        commands[0]
    );
    assert!(commands[0].ends_with("'/videos/my clip.mp4'"));
}
