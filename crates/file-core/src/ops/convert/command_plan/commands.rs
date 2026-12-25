//! 整条 ffmpeg 参数。执行和界面上的预览都从这里拿，两边看到的是同一条。

use std::path::Path;

use super::super::media_facts::PictureFacts;
use super::super::tuning::{
    AudioEncoder, Carry, ChromaSampling, FastStart, ImageCompression, Passes, RateControl,
    TrackChoice,
};
use super::super::{
    AudioTargetFormat, ConversionRequest, ConversionTarget, ImageTargetFormat, QualitySpec,
    VideoTargetFormat,
};
use super::audio::{audio_target_args, audio_track_args};
use super::video::{
    frame_rate_args, gif_stream_args, image_filter_args, picture_filter_args, video_codec_args,
    EncodingPass, PictureRoute,
};
use super::{
    input_args, overwrite_args, source_args, trim_length_args, ImageEncodingParameter, ResolvedRate,
};
use crate::FileError;

pub(in super::super) fn gif_command(
    request: &ConversionRequest,
    output: &Path,
) -> Result<Vec<String>, FileError> {
    let QualitySpec::Preset(preset) = request.quality else {
        return Err(FileError::InvalidInput {
            path: request.source.clone(),
            message: "gif output requires a quality preset".to_owned(),
        });
    };
    let mut args = input_args(request);
    args.extend(gif_stream_args(preset, request));
    args.extend(tail_args(request, output));
    Ok(args)
}

/// 一次视频转换里不随走哪条路变的几样。
#[derive(Clone, Copy)]
pub(in super::super) struct VideoEncode<'a> {
    pub request: &'a ConversionRequest,
    pub format: VideoTargetFormat,
    pub rate: Option<ResolvedRate>,
    pub picture: Option<&'a PictureFacts>,
}

/// 走这条路的命令；两遍编码是两条，`pass_log` 是两遍之间传统计数据的文件名前缀。
pub(in super::super) fn video_commands(
    encode: VideoEncode<'_>,
    route: PictureRoute<'_>,
    pass_log: Option<&Path>,
    output: &Path,
) -> Vec<Vec<String>> {
    let VideoEncode {
        request,
        format,
        rate,
        picture: facts,
    } = encode;
    let input = || {
        let mut args = overwrite_args();
        args.extend(route.decoding_args());
        args.extend(source_args(request));
        args
    };
    let picture = |pass: Option<EncodingPass<'_>>| {
        let mut args = video_codec_args(route, &request.tuning, &request.quality, rate, pass);
        args.extend(picture_filter_args(request, facts, route));
        args.extend(frame_rate_args(request));
        args
    };
    let whole = |pass: Option<EncodingPass<'_>>| {
        let mut args = input();
        args.extend(video_map_args(format, request));
        args.extend(picture(pass));
        args.extend(audio_track_args(default_track(format), request, rate));
        args.extend(container_args(format, request));
        args.extend(tail_args(request, output));
        args
    };
    let Some(log) = pass_log else {
        return vec![whole(None)];
    };
    // 第一遍只为收画面的统计数据，不出声音和字幕，写到空设备。
    let mut first = input();
    first.extend(picture(Some(EncodingPass { number: 1, log })));
    first.extend(["-an", "-sn", "-f", "null"].map(str::to_owned));
    first.extend(tail_args(request, Path::new("/dev/null")));
    vec![first, whole(Some(EncodingPass { number: 2, log }))]
}

/// 这次要不要两遍：只有按码率编时第一遍的统计才用得上。
pub(in super::super) fn needs_two_passes(
    request: &ConversionRequest,
    rate: Option<ResolvedRate>,
) -> bool {
    request.tuning.passes == Some(Passes::Two)
        && (rate.is_some() || matches!(request.tuning.rate, Some(RateControl::AverageKbps(_))))
}

pub(in super::super) fn audio_command(
    request: &ConversionRequest,
    format: AudioTargetFormat,
    rate: Option<ResolvedRate>,
    output: &Path,
) -> Result<Vec<String>, FileError> {
    let mut args = input_args(request);
    if let Some(TrackChoice::Only(number)) = request.tuning.audio_tracks {
        args.extend(["-map".to_owned(), format!("0:a:{}", number.get() - 1)]);
    }
    args.extend(audio_target_args(format, request, rate)?);
    args.extend(carry_args(request));
    if format == AudioTargetFormat::M4a && request.tuning.faststart == Some(FastStart::On) {
        args.extend(faststart_flags());
    }
    args.extend(tail_args(request, output));
    Ok(args)
}

/// 一次图片编码要的东西。
pub(in super::super) struct ImageEncode {
    pub format: ImageTargetFormat,
    pub parameter: ImageEncodingParameter,
}

pub(in super::super) fn image_command(
    request: &ConversionRequest,
    encode: ImageEncode,
    output: &Path,
) -> Result<Vec<String>, FileError> {
    let invalid = |message: &str| FileError::InvalidInput {
        path: request.source.clone(),
        message: message.to_owned(),
    };
    if encode.format == ImageTargetFormat::Gif {
        return gif_command(request, output);
    }
    let mut args = input_args(request);
    args.extend(image_filter_args(request));
    let lossless = request.tuning.image_compression == Some(ImageCompression::Lossless);
    match (encode.format, encode.parameter) {
        (ImageTargetFormat::Webp, ImageEncodingParameter::EncoderQuality(quality)) => {
            let encoder = if request.encoders.contains("libwebp_anim") {
                "libwebp_anim"
            } else {
                "libwebp"
            };
            let lossless = if lossless { "1" } else { "0" };
            args.extend(
                [
                    "-c:v",
                    encoder,
                    "-lossless",
                    lossless,
                    "-quality",
                    &quality.to_string(),
                ]
                .map(str::to_owned),
            );
        }
        (ImageTargetFormat::Jxl, ImageEncodingParameter::EncoderQuality(quality)) => {
            args.extend(["-c:v".to_owned(), "libjxl".to_owned()]);
            if lossless {
                args.extend(["-distance".to_owned(), "0".to_owned()]);
            } else {
                args.extend(["-q:v".to_owned(), quality.to_string()]);
            }
        }
        (ImageTargetFormat::Avif, ImageEncodingParameter::AvifCrf(crf)) => {
            let chroma = request.tuning.chroma.unwrap_or(ChromaSampling::Quarter);
            // libsvtav1 只会 4:2:0。
            let encoder =
                if request.encoders.contains("libsvtav1") && chroma == ChromaSampling::Quarter {
                    "libsvtav1"
                } else {
                    "libaom-av1"
                };
            if !request.encoders.contains(encoder) {
                return Err(FileError::Convert {
                    path: request.source.clone(),
                    message: "ffmpeg has no AV1 encoder for avif output".to_owned(),
                });
            }
            let pixel_format = match chroma {
                ChromaSampling::Quarter => "yuv420p",
                ChromaSampling::Half => "yuv422p",
                ChromaSampling::Full => "yuv444p",
            };
            args.extend(
                [
                    "-frames:v",
                    "1",
                    "-c:v",
                    encoder,
                    "-crf",
                    &crf.to_string(),
                    "-pix_fmt",
                    pixel_format,
                ]
                .map(str::to_owned),
            );
        }
        _ => return Err(invalid("this target is not a tunable ffmpeg image encode")),
    }
    args.extend(tail_args(request, output));
    Ok(args)
}

fn default_track(format: VideoTargetFormat) -> AudioEncoder {
    AudioEncoder::track_choices(format)[0]
}

/// 指定了音轨或字幕轨时要自己写全 `-map`：一写 `-map`，ffmpeg 就不再替别的流做选择。
fn video_map_args(format: VideoTargetFormat, request: &ConversionRequest) -> Vec<String> {
    let audio = request.tuning.audio_tracks;
    let subtitles = request.tuning.subtitle_tracks;
    let picks_subtitles = matches!(subtitles, Some(TrackChoice::All | TrackChoice::Only(_)));
    let mut args = Vec::new();
    if audio.is_some() || picks_subtitles {
        args.extend(["-map".to_owned(), "0:V:0".to_owned()]);
        let audio_map = match audio {
            None => Some("0:a:0?".to_owned()),
            Some(TrackChoice::All) => Some("0:a?".to_owned()),
            Some(TrackChoice::Only(number)) => Some(format!("0:a:{}", number.get() - 1)),
            Some(TrackChoice::Discard) => None,
        };
        if let Some(audio_map) = audio_map {
            args.extend(["-map".to_owned(), audio_map]);
        }
    }
    let subtitle_map = match subtitles {
        None => return args,
        Some(TrackChoice::Discard) => {
            args.push("-sn".to_owned());
            return args;
        }
        Some(TrackChoice::All) => "0:s?".to_owned(),
        Some(TrackChoice::Only(number)) => format!("0:s:{}", number.get() - 1),
    };
    // 字幕编码跟着容器走：MP4/MOV 只装 mov_text，WebM 只装 webvtt。
    let codec = match format {
        VideoTargetFormat::Mp4H264 | VideoTargetFormat::Mp4H265 | VideoTargetFormat::MovH264 => {
            "mov_text"
        }
        VideoTargetFormat::WebmVp9 | VideoTargetFormat::WebmAv1 => "webvtt",
        VideoTargetFormat::MkvH265
        | VideoTargetFormat::MkvAv1
        | VideoTargetFormat::AviMpeg4
        | VideoTargetFormat::Gif => "copy",
    };
    args.extend([
        "-map".to_owned(),
        subtitle_map,
        "-c:s".to_owned(),
        codec.to_owned(),
    ]);
    args
}

fn container_args(format: VideoTargetFormat, request: &ConversionRequest) -> Vec<String> {
    let mut args = match format {
        VideoTargetFormat::Mp4H264 | VideoTargetFormat::Mp4H265 | VideoTargetFormat::MovH264
            if request.tuning.faststart != Some(FastStart::Off) =>
        {
            faststart_flags()
        }
        VideoTargetFormat::Mp4H264
        | VideoTargetFormat::Mp4H265
        | VideoTargetFormat::MovH264
        | VideoTargetFormat::MkvH265
        | VideoTargetFormat::MkvAv1
        | VideoTargetFormat::WebmVp9
        | VideoTargetFormat::WebmAv1
        | VideoTargetFormat::AviMpeg4
        | VideoTargetFormat::Gif => Vec::new(),
    };
    args.extend(carry_args(request));
    args
}

fn faststart_flags() -> Vec<String> {
    vec!["-movflags".to_owned(), "+faststart".to_owned()]
}

/// 元数据、章节带不带。
fn carry_args(request: &ConversionRequest) -> Vec<String> {
    let mut args = Vec::new();
    for (flag, carry) in [
        ("-map_metadata", request.tuning.metadata),
        ("-map_chapters", request.tuning.chapters),
    ] {
        if let Some(carry) = carry {
            let input = match carry {
                Carry::Keep => "0",
                Carry::Remove => "-1",
            };
            args.extend([flag.to_owned(), input.to_owned()]);
        }
    }
    args
}

/// 每条命令的收尾：截取长度、线程数、附加参数（放最后才盖得过前面的），然后是输出。
fn tail_args(request: &ConversionRequest, output: &Path) -> Vec<String> {
    let mut args = trim_length_args(request.edits.trim);
    if let Some(threads) = request.tuning.threads {
        args.extend(["-threads".to_owned(), threads.to_string()]);
    }
    args.extend(picture_muxer_args(request.target).map(str::to_owned));
    args.extend_from_slice(request.tuning.extra_args.as_slice());
    args.push(output.to_string_lossy().into_owned());
    args
}

/// 写图片时点明封装：不点明的话，路径里（文件夹名也算）带 `%d` 就被当成一串图片的编号模板，写到别的名字上去，
/// 盖掉别人的文件。
fn picture_muxer_args(target: ConversionTarget) -> impl Iterator<Item = &'static str> {
    let args: &[_] = match target {
        ConversionTarget::Image(ImageTargetFormat::Webp) => &["-f", "webp"],
        ConversionTarget::Image(ImageTargetFormat::Avif) => &["-f", "avif"],
        ConversionTarget::Image(ImageTargetFormat::Jxl) => &["-f", "image2", "-update", "1"],
        ConversionTarget::Image(ImageTargetFormat::Gif)
        | ConversionTarget::Video(VideoTargetFormat::Gif) => &["-f", "gif"],
        // 这几种图片不经 ffmpeg；音视频的封装没有编号模板。
        ConversionTarget::Image(
            ImageTargetFormat::Jpeg
            | ImageTargetFormat::Png
            | ImageTargetFormat::Tiff
            | ImageTargetFormat::Bmp
            | ImageTargetFormat::Ico,
        )
        | ConversionTarget::Video(_)
        | ConversionTarget::Audio(_) => &[],
    };
    args.iter().copied()
}
