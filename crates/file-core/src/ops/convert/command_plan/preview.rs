//! 不执行，只给出这次转换将要跑的命令。

use std::path::Path;
use std::time::Duration;

use super::super::{
    ConversionRequest, ConversionTarget, ImageTargetFormat, MediaFacts, QualitySpec,
    VideoTargetFormat,
};
use super::commands::{
    audio_command, gif_command, image_command, needs_two_passes, video_commands, ImageEncode,
    VideoEncode,
};
use super::{image_parameter, picture_routes, resolve_targeted_rate};
use crate::FileError;

/// 两遍编码的临时目录在预览里的写法：真正的名字到开跑才有。
const PREVIEW_PASS_LOG: &str = "/tmp/bennu-pass/pass";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversionPreview {
    /// 依次执行的几条命令。
    Commands(Vec<String>),
    /// 按目标大小压图片：反复试编，这一条只是起点。
    SizeSearch(String),
    /// 这种图片在解码进程和内置编码器里做，不经 ffmpeg。
    BuiltInEncoder,
    /// 按大小编音视频：码率要等知道时长才算得出。
    NeedsDuration,
}

/// 输出名按没有重名算（实际撞名时加 `_1`）；视频给的是先试的那条路。`facts` 是从源里读出来的，还没读完时没有。
pub fn preview_conversion(
    request: &ConversionRequest,
    facts: Option<&MediaFacts>,
) -> Result<ConversionPreview, FileError> {
    let duration = facts.and_then(|facts| facts.duration);
    let output = preview_output(request)?;
    let sized = matches!(request.quality, QualitySpec::TargetBytes(_));
    let commands = match request.target {
        ConversionTarget::Image(
            ImageTargetFormat::Jpeg
            | ImageTargetFormat::Png
            | ImageTargetFormat::Tiff
            | ImageTargetFormat::Bmp
            | ImageTargetFormat::Ico,
        ) => return Ok(ConversionPreview::BuiltInEncoder),
        ConversionTarget::Image(format) => {
            let preset = match request.quality {
                QualitySpec::Preset(preset) => preset,
                // 按大小时从最高质量试起。
                QualitySpec::TargetBytes(_) | QualitySpec::Lossless => {
                    super::super::ConversionQualityPreset::High
                }
            };
            let encode = ImageEncode {
                format,
                parameter: image_parameter(request, format, preset),
            };
            let command = command_line(&image_command(request, encode, &output)?);
            return Ok(if sized {
                ConversionPreview::SizeSearch(command)
            } else {
                ConversionPreview::Commands(vec![command])
            });
        }
        ConversionTarget::Video(VideoTargetFormat::Gif) => vec![gif_command(request, &output)?],
        ConversionTarget::Video(format) => {
            if sized && duration.is_none() {
                return Ok(ConversionPreview::NeedsDuration);
            }
            let rate = resolve_targeted_rate(request, clipped(request, duration)?)?;
            let pass_log = needs_two_passes(request, rate).then_some(Path::new(PREVIEW_PASS_LOG));
            let picture = facts.and_then(|facts| facts.picture.as_ref());
            let encode = VideoEncode {
                request,
                format,
                rate,
                picture,
            };
            let route = picture_routes(request, format, picture)?[0];
            video_commands(encode, route, pass_log, &output)
        }
        ConversionTarget::Audio(format) => {
            if sized && duration.is_none() {
                return Ok(ConversionPreview::NeedsDuration);
            }
            let rate = resolve_targeted_rate(request, clipped(request, duration)?)?;
            vec![audio_command(request, format, rate, &output)?]
        }
    };
    Ok(ConversionPreview::Commands(
        commands.iter().map(|args| command_line(args)).collect(),
    ))
}

fn clipped(
    request: &ConversionRequest,
    duration: Option<Duration>,
) -> Result<Option<Duration>, FileError> {
    let Some(total) = duration else {
        return Ok(None);
    };
    request
        .edits
        .trim
        .clipped_duration(total)
        .map(Some)
        .ok_or_else(|| FileError::Convert {
            path: request.source.clone(),
            message: "the trim range is outside the media".to_owned(),
        })
}

fn preview_output(request: &ConversionRequest) -> Result<std::path::PathBuf, FileError> {
    let (Some(directory), Some(stem)) = (
        request.output.directory_for(&request.source),
        request.source.file_stem(),
    ) else {
        return Err(FileError::InvalidInput {
            path: request.source.clone(),
            message: "source path has no file name".to_owned(),
        });
    };
    let mut name = stem.to_os_string();
    name.push(".");
    name.push(request.target.extension());
    Ok(directory.join(name))
}

/// 照 shell 的引号规则拼成一行，复制到终端里能原样跑。
fn command_line(args: &[String]) -> String {
    let mut line = String::from("ffmpeg");
    for arg in args {
        line.push(' ');
        match shlex::try_quote(arg) {
            Ok(quoted) => line.push_str(&quoted),
            // 只有带 NUL 的串引不了，而路径和参数里不可能有。
            Err(error) => unreachable!("argument with a nul byte: {error}"),
        }
    }
    line
}
