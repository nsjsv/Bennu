use std::path::PathBuf;

use display_renderer::VideoCard;

use super::super::card::{CardEncoder, CardEncoding, EncodingUnit};
use super::super::media_facts::PictureFacts;
use super::super::tuning::{AudioEncoder, EncodeTuning, FilterStrength, RateControl, VideoEncoder};
use super::super::AudioChannelSpec;
use super::audio::quality_mode_audio_args;
use super::video::{gif_stream_args, image_filter_args};
use super::*;
use crate::ops::convert::{
    ConversionEncoderAvailability, ConversionRequest, ConversionTarget, MediaEdits, OutputLocation,
    PhotoMetadata, ResizeSpec, VideoRotation,
};

fn request(target: ConversionTarget, quality: QualitySpec) -> ConversionRequest {
    ConversionRequest {
        source: PathBuf::from("/tmp/convert-tests/clip.mov"),
        target,
        quality,
        resize: ResizeSpec::Keep,
        fps_override: None,
        audio_channels: AudioChannelSpec::Keep,
        edits: MediaEdits::default(),
        photo_metadata: PhotoMetadata::Keep,
        output: OutputLocation::BesideSource,
        tuning: EncodeTuning::default(),
        encoders: listed_encoders(),
    }
}

/// 系统的 ffmpeg 什么都会，没有能用的显卡。
fn listed_encoders() -> ConversionEncoderAvailability {
    ConversionEncoderAvailability::from_encoder_names([
        "libx264",
        "libx265",
        "libsvtav1",
        "libvpx-vp9",
        "mpeg4",
        "hevc_vaapi",
    ])
}

fn card() -> VideoCard {
    VideoCard::Vaapi {
        render_node: PathBuf::from("/dev/dri/renderD129"),
    }
}

/// 还有一块会编 H.264、H.265 的卡，H.265 要用省电的那个部件。
fn encoders_with_a_card() -> ConversionEncoderAvailability {
    listed_encoders().with_card(CardEncoding::new(
        card(),
        vec![
            (VideoEncoder::H264Vaapi, EncodingUnit::Main),
            (VideoEncoder::HevcVaapi, EncodingUnit::LowPower),
        ],
    ))
}

#[test]
fn every_video_target_but_gif_has_encoders() {
    for format in [
        VideoTargetFormat::Mp4H264,
        VideoTargetFormat::Mp4H265,
        VideoTargetFormat::MkvH265,
        VideoTargetFormat::MkvAv1,
        VideoTargetFormat::WebmVp9,
        VideoTargetFormat::WebmAv1,
        VideoTargetFormat::MovH264,
        VideoTargetFormat::AviMpeg4,
    ] {
        assert!(!VideoEncoder::choices(format).is_empty(), "{format:?}");
        assert!(
            !AudioEncoder::track_choices(format).is_empty(),
            "{format:?}"
        );
    }
}

#[test]
fn target_size_resolves_video_bitrate_estimate() {
    let request = request(
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        QualitySpec::TargetBytes(1024 * 1024),
    );
    let rate = resolve_targeted_rate(&request, Some(Duration::from_secs(60)))
        .expect("resolves")
        .expect("video rate");
    let ResolvedRate::Video {
        video_bps,
        audio_bps,
    } = rate
    else {
        panic!("expected video rate");
    };
    // 1MB / 60s ≈ 139k bps 总预算,扣 96k 音轨后视频预算低于下限 → 钳制。
    assert_eq!(video_bps, MIN_VIDEO_BITRATE_BPS);
    assert_eq!(audio_bps, TRACK_AUDIO_BITRATE_BPS_TARGET_MODE);
}

#[test]
fn gif_target_size_is_rejected_by_validation() {
    let request = request(
        ConversionTarget::Video(VideoTargetFormat::Gif),
        QualitySpec::TargetBytes(1024 * 1024),
    );
    assert!(
        resolve_targeted_rate(&request, Some(Duration::from_secs(60)))
            .expect("resolves")
            .is_none()
    );
}

#[test]
fn target_size_requires_duration() {
    let request = request(
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        QualitySpec::TargetBytes(1024 * 1024),
    );
    assert!(resolve_targeted_rate(&request, None).is_err());
}

#[test]
fn mp3_bitrate_steps_pick_largest_affordable() {
    let request = request(
        ConversionTarget::Audio(AudioTargetFormat::Mp3),
        QualitySpec::TargetBytes(1_000_000),
    );
    // 1MB / 100s ≈ 78.4k bps 预算 → 选 64k 档。
    let rate = resolve_targeted_rate(&request, Some(Duration::from_secs(100)))
        .expect("resolves")
        .expect("audio rate");
    assert_eq!(rate, ResolvedRate::Audio { bps: 64_000 });
}

#[test]
fn scale_filter_caps_the_long_edge_without_upscaling() {
    assert_eq!(
        filters(VideoRotation::None, ResizeSpec::LongEdge(1920)),
        vec![
            "-vf".to_owned(),
            "scale='min(1920,iw)':'min(1920,ih)'\
             :force_original_aspect_ratio=decrease:force_divisible_by=2"
                .to_owned()
        ]
    );
    assert_eq!(
        filters(VideoRotation::None, ResizeSpec::Percent(50)),
        vec!["-vf".to_owned(), "scale=trunc(iw*50/100/2)*2:-2".to_owned()]
    );
    assert!(filters(VideoRotation::None, ResizeSpec::Keep).is_empty());
}

#[test]
fn rotation_runs_before_scaling() {
    assert_eq!(
        filters(VideoRotation::Clockwise, ResizeSpec::Percent(50)),
        vec![
            "-vf".to_owned(),
            "transpose=1,scale=trunc(iw*50/100/2)*2:-2".to_owned()
        ]
    );
    assert_eq!(
        filters(VideoRotation::HalfTurn, ResizeSpec::Keep),
        vec!["-vf".to_owned(), "hflip,vflip".to_owned()]
    );
    let gif = gif(
        ConversionQualityPreset::Low,
        VideoRotation::CounterClockwise,
        ResizeSpec::Keep,
        None,
    );
    assert!(gif[1].starts_with("fps=10,transpose=2,split"));
}

#[test]
fn trim_seeks_on_input_and_limits_the_output_length() {
    let mut request = request(
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    request.edits.trim = TrimRange {
        start: Some(Duration::from_secs(10)),
        end: Some(Duration::from_millis(25_500)),
    };
    assert_eq!(
        input_args(&request),
        [
            "-y",
            "-nostdin",
            "-ss",
            "10.000",
            "-i",
            "/tmp/convert-tests/clip.mov"
        ]
    );
    assert_eq!(trim_length_args(request.edits.trim), ["-t", "15.500"]);
    let only_end = TrimRange {
        start: None,
        end: Some(Duration::from_secs(5)),
    };
    assert_eq!(trim_length_args(only_end), ["-t", "5.000"]);
    assert!(trim_length_args(TrimRange::default()).is_empty());
}

#[test]
fn removing_sound_drops_the_track_and_its_budget() {
    let mut silent = request(
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    silent.edits.sound = VideoSound::Remove;
    let args = command(&silent, None);
    assert!(args.iter().any(|arg| arg == "-an"));
    assert!(!args.iter().any(|arg| arg == "-c:a"));

    let mut request = request(
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        QualitySpec::TargetBytes(1024 * 1024),
    );
    request.edits.sound = VideoSound::Remove;
    let rate = resolve_targeted_rate(&request, Some(Duration::from_secs(60)))
        .expect("resolves")
        .expect("video rate");
    let ResolvedRate::Video { audio_bps, .. } = rate else {
        panic!("expected a video rate");
    };
    assert_eq!(audio_bps, 0);
}

#[test]
fn video_stream_args_follow_plan_table() {
    let args_for = |format, preset, rate| {
        let request = request(ConversionTarget::Video(format), QualitySpec::Preset(preset));
        command(&request, rate)
    };
    let has = |args: &[String], pair: [&str; 2]| args.windows(2).any(|window| window == pair);
    use ConversionQualityPreset::{High, Low, Medium};

    let crf_args = args_for(VideoTargetFormat::Mp4H264, Medium, None);
    assert!(has(&crf_args, ["-crf", "23"]));
    assert!(has(&crf_args, ["-c:a", "aac"]));

    let rate = Some(ResolvedRate::Video {
        video_bps: 400_000,
        audio_bps: 96_000,
    });
    let rate_args = args_for(VideoTargetFormat::Mp4H264, Medium, rate);
    assert!(has(&rate_args, ["-b:v", "400k"]));
    assert!(has(&rate_args, ["-maxrate", "600k"]));
    assert!(has(&rate_args, ["-b:a", "96k"]));

    let vp9_args = args_for(VideoTargetFormat::WebmVp9, Low, None);
    assert!(has(&vp9_args, ["-b:v", "0"]));
    assert!(has(&vp9_args, ["-crf", "35"]));

    // AVI 的 mpeg4 用 -q:v 档位 + mp3 音轨。
    let avi_args = args_for(VideoTargetFormat::AviMpeg4, High, None);
    assert!(has(&avi_args, ["-q:v", "2"]));
    assert!(has(&avi_args, ["-c:a", "libmp3lame"]));
}

/// 没设任何高级参数时的整条命令，和只有格式、质量时一字不差。
#[test]
fn untouched_tuning_adds_no_arguments() {
    let request = request(
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    assert_eq!(
        command(&request, None).join(" "),
        "-y -nostdin -i /tmp/convert-tests/clip.mov -c:v libx264 -preset medium -crf 23 \
         -c:a aac -b:a 128k -movflags +faststart /tmp/convert-tests/clip.mp4"
    );
}

/// 用得了显卡就先用显卡，帧能不搬就不搬；最后才用 CPU。
#[test]
fn the_card_is_tried_first_and_the_cpu_last() {
    let h264 = VideoTargetFormat::Mp4H264;
    fn routes(request: &ConversionRequest) -> Result<Vec<PictureRoute<'_>>, FileError> {
        picture_routes(
            request,
            VideoTargetFormat::Mp4H264,
            Some(&upright_picture()),
        )
    }
    let mut request = request(
        ConversionTarget::Video(h264),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    let cpu = PictureRoute::Cpu(VideoEncoder::X264);
    // ffmpeg 列了显卡的编码器、卡上没试成的不算。
    assert_eq!(routes(&request).expect("routes"), [cpu]);

    request.encoders = encoders_with_a_card();
    let card = card();
    let on_card = CardEncoder {
        encoder: VideoEncoder::H264Vaapi,
        unit: EncodingUnit::Main,
        card: &card,
    };
    let through_memory = PictureRoute::ThroughMemory(on_card);
    assert_eq!(
        routes(&request).expect("routes"),
        [PictureRoute::WithinCard(on_card), through_memory, cpu]
    );

    // 旋转标记要靠内存里的滤镜转正；还没读出带没带时也当带着。
    let rotated = PictureFacts {
        is_marked_rotated: true,
        ..upright_picture()
    };
    for picture in [Some(&rotated), None] {
        assert_eq!(
            picture_routes(&request, h264, picture).expect("routes"),
            [through_memory, cpu]
        );
    }

    // 滤镜在内存里跑，帧得搬出来。
    let mut filtered = request.clone();
    filtered.tuning.sharpen = Some(FilterStrength::Light);
    assert_eq!(routes(&filtered).expect("routes"), [through_memory, cpu]);

    // 只对这个编码器有意义的值，换到别的编码器上就不算数了：编不了要报出来。
    let mut tied = filtered.clone();
    tied.tuning.rate = Some(RateControl::ConstantQuantizer(20));
    assert_eq!(routes(&tied).expect("routes"), [through_memory]);

    // 选了 CPU 的就只用 CPU；选了这台机器没有的报错。
    request.tuning.video_encoder = Some(VideoEncoder::X264);
    assert_eq!(routes(&request).expect("routes"), [cpu]);
    request.tuning.video_encoder = Some(VideoEncoder::H264Nvenc);
    routes(&request).expect_err("no such card");
}

#[test]
fn frames_reach_the_card_in_a_format_its_encoder_takes() {
    let command_with = |target, edit: fn(&mut EncodeTuning)| {
        let mut request = request(
            ConversionTarget::Video(target),
            QualitySpec::Preset(ConversionQualityPreset::Medium),
        );
        request.encoders = encoders_with_a_card();
        edit(&mut request.tuning);
        command(&request, None).join(" ")
    };
    assert_eq!(
        command_with(VideoTargetFormat::MkvH265, |_| {}),
        "-y -nostdin -init_hw_device vaapi=hw:/dev/dri/renderD129 -hwaccel vaapi \
         -hwaccel_device hw -filter_hw_device hw -hwaccel_output_format vaapi \
         -i /tmp/convert-tests/clip.mov -c:v hevc_vaapi -low_power 1 -qp 31 \
         -vf format=nv12|p010le|vaapi,hwupload -c:a aac -b:a 128k /tmp/convert-tests/clip.mkv"
    );
    // 帧搬出来过的不再写显卡自己的格式；指定了位深的只剩那一种，也不另写 `-pix_fmt`。
    let sharpened = command_with(VideoTargetFormat::MkvH265, |tuning| {
        tuning.sharpen = Some(FilterStrength::Light);
        tuning.pixel_format = Some("p010le");
    });
    assert!(
        sharpened.contains("-vf unsharp=5:5:0.5,format=p010le,hwupload "),
        "{sharpened}"
    );
    assert!(!sharpened.contains("-hwaccel_output_format"), "{sharpened}");
    assert!(!sharpened.contains("-pix_fmt"), "{sharpened}");
}

#[test]
fn gif_stream_args_build_palette_chain() {
    let args = gif(
        ConversionQualityPreset::Medium,
        VideoRotation::None,
        ResizeSpec::LongEdge(480),
        None,
    );
    let filter = args
        .iter()
        .position(|arg| arg == "-filter_complex")
        .map(|index| args[index + 1].clone())
        .expect("filter complex");
    assert!(filter.starts_with("fps=15,"));
    assert!(filter.contains(
        "scale='min(480,iw)':'min(480,ih)'\
         :force_original_aspect_ratio=decrease:force_divisible_by=2:flags=lanczos"
    ));
    assert!(filter.contains("palettegen=max_colors=128"));
    assert!(filter.contains("paletteuse=dither=sierra2_4a"));
    assert!(args.iter().any(|arg| arg == "-an"));

    // 帧率覆盖优先于档位默认。
    let overridden = gif(
        ConversionQualityPreset::High,
        VideoRotation::None,
        ResizeSpec::Keep,
        Some(12),
    );
    let filter = overridden
        .iter()
        .position(|arg| arg == "-filter_complex")
        .map(|index| overridden[index + 1].clone())
        .expect("filter complex");
    assert!(filter.starts_with("fps=12,"));
    assert!(filter.contains("palettegen=max_colors=256"));
}

#[test]
fn audio_quality_presets_map_to_bitrate_ladder() {
    assert_eq!(
        quality_mode_audio_args(AudioEncoder::Mp3, ConversionQualityPreset::High),
        vec!["-b:a".to_owned(), "320k".to_owned()]
    );
    assert_eq!(
        quality_mode_audio_args(AudioEncoder::Aac, ConversionQualityPreset::Low),
        vec!["-b:a".to_owned(), "128k".to_owned()]
    );
    assert_eq!(
        quality_mode_audio_args(AudioEncoder::Opus, ConversionQualityPreset::Medium),
        vec!["-b:a".to_owned(), "128k".to_owned()]
    );
    assert_eq!(
        quality_mode_audio_args(AudioEncoder::Vorbis, ConversionQualityPreset::High),
        vec!["-q:a".to_owned(), "8".to_owned()]
    );
    assert!(quality_mode_audio_args(AudioEncoder::Pcm16, ConversionQualityPreset::High).is_empty());
}

/// 没有旋转标记、没写明颜色的源。
fn upright_picture() -> PictureFacts {
    PictureFacts {
        is_marked_rotated: false,
        is_hdr: false,
        missing_color_tags: Some("setparams=colorspace=bt709".to_owned()),
    }
}

fn command(request: &ConversionRequest, rate: Option<ResolvedRate>) -> Vec<String> {
    let ConversionTarget::Video(format) = request.target else {
        panic!("a video request");
    };
    let output = PathBuf::from("/tmp/convert-tests/clip").with_extension(format.extension());
    let picture = upright_picture();
    let route = picture_routes(request, format, Some(&picture)).expect("routes")[0];
    let encode = VideoEncode {
        request,
        format,
        rate,
        picture: Some(&picture),
    };
    video_commands(encode, route, None, &output).remove(0)
}

fn edited(rotation: VideoRotation, resize: ResizeSpec) -> ConversionRequest {
    let mut request = request(
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    request.edits.rotation = rotation;
    request.resize = resize;
    request
}

fn filters(rotation: VideoRotation, resize: ResizeSpec) -> Vec<String> {
    image_filter_args(&edited(rotation, resize))
}

fn gif(
    preset: ConversionQualityPreset,
    rotation: VideoRotation,
    resize: ResizeSpec,
    fps: Option<u32>,
) -> Vec<String> {
    let mut request = edited(rotation, resize);
    request.fps_override = fps;
    gif_stream_args(preset, &request)
}
