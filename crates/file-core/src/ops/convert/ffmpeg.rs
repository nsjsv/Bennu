use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;

use super::super::FileOperationControls;
use display_renderer::CUDA_IN_PCI_ORDER;

use super::command_plan::{
    audio_command, gif_command, image_command, image_parameter, needs_two_passes, picture_routes,
    resolve_targeted_rate, video_commands, ImageEncode, ImageEncodingParameter, PictureRoute,
    VideoEncode,
};
use super::media_facts::media_facts;
use super::media_tools::{has_audio_stream, locate_media_tool, FFMPEG_TOOL_CANDIDATES};
use super::{
    output_reaches_target, output_satisfies_target, AudioTargetFormat, ConversionRequest,
    ConversionTarget, ImageTargetFormat, MediaFacts, QualitySpec, VideoTargetFormat,
};
use crate::FileError;

/// stderr 最多保留的尾部字节数:错误诊断只需要 ffmpeg 输出的结尾部分。
const CHILD_STDERR_TAIL_LIMIT: usize = 4 * 1024;
/// 图片体积模式二分轮次上限;每轮一次真实编码。
const IMAGE_TARGET_SEARCH_ROUNDS: u8 = 5;

/// ffmpeg 引擎统一入口:图片(WebP/AVIF)与视频、音频转换。
pub(super) async fn convert_losing_source(
    request: &ConversionRequest,
    output: &Path,
    controls: &FileOperationControls,
) -> Result<u64, FileError> {
    if !reads_as_a_template(&request.source) {
        return convert_readable_source(request, output, controls).await;
    }
    let original = &request.source;
    let failed = |error: std::io::Error| FileError::Convert {
        path: original.clone(),
        message: format!("could not link the source for ffmpeg: {error}"),
    };
    let directory = tempfile::tempdir().map_err(failed)?;
    let mut source = directory.path().join("source");
    if let Some(extension) = original.extension() {
        source.set_extension(extension);
    }
    std::os::unix::fs::symlink(original, &source).map_err(failed)?;
    let request = ConversionRequest {
        source,
        ..request.clone()
    };
    convert_readable_source(&request, output, controls)
        .await
        .map_err(|error| match error {
            FileError::Convert { message, .. } => FileError::Convert {
                path: original.clone(),
                message,
            },
            FileError::InvalidInput { message, .. } => FileError::InvalidInput {
                path: original.clone(),
                message,
            },
            FileError::NoAudioTrack { .. } => FileError::NoAudioTrack {
                path: original.clone(),
            },
            other => other,
        })
}

/// 源路径里（文件夹名也算）有 `%`：ffmpeg 读图片时会把 `%d` 当成一串图片的编号，去读别的文件，也没有写法能
/// 关掉。这时经一个名字干净的链接读。
fn reads_as_a_template(source: &Path) -> bool {
    source.as_os_str().as_encoded_bytes().contains(&b'%')
}

async fn convert_readable_source(
    request: &ConversionRequest,
    output: &Path,
    controls: &FileOperationControls,
) -> Result<u64, FileError> {
    controls.checkpoint_now()?;
    let Some(ffmpeg_command) = locate_media_tool(&FFMPEG_TOOL_CANDIDATES).await else {
        return Err(FileError::Convert {
            path: request.source.clone(),
            message: "ffmpeg is required for this conversion but was not found".to_owned(),
        });
    };
    match request.target {
        ConversionTarget::Image(format) => {
            convert_image_format(request, output, format, &ffmpeg_command, controls).await
        }
        ConversionTarget::Video(format) => {
            convert_video_format(request, output, format, &ffmpeg_command, controls).await
        }
        ConversionTarget::Audio(format) => {
            convert_audio_format(request, output, format, &ffmpeg_command, controls).await
        }
    }
}

async fn convert_image_format(
    request: &ConversionRequest,
    output: &Path,
    format: ImageTargetFormat,
    ffmpeg_command: &str,
    controls: &FileOperationControls,
) -> Result<u64, FileError> {
    let parameter = match (format, &request.quality) {
        (
            ImageTargetFormat::Webp | ImageTargetFormat::Avif | ImageTargetFormat::Jxl,
            QualitySpec::Lossless,
        ) => {
            return Err(FileError::InvalidInput {
                path: request.source.clone(),
                message: "lossy image output does not accept lossless quality".to_owned(),
            })
        }
        (ImageTargetFormat::Webp | ImageTargetFormat::Jxl, QualitySpec::TargetBytes(_)) => {
            return encode_image_towards_target(
                request,
                output,
                format,
                ImageEncodingParameter::EncoderQuality(100),
                ffmpeg_command,
                controls,
            )
            .await;
        }
        (ImageTargetFormat::Avif, QualitySpec::TargetBytes(_)) => {
            return encode_image_towards_target(
                request,
                output,
                format,
                ImageEncodingParameter::AvifCrf(0),
                ffmpeg_command,
                controls,
            )
            .await;
        }
        (
            ImageTargetFormat::Webp | ImageTargetFormat::Avif | ImageTargetFormat::Jxl,
            QualitySpec::Preset(preset),
        ) => image_parameter(request, format, *preset),
        // GIF 只有调色板档位，参数不从质量值来。
        (ImageTargetFormat::Gif, QualitySpec::Preset(_)) => {
            ImageEncodingParameter::EncoderQuality(100)
        }
        (ImageTargetFormat::Gif, _) => {
            return Err(FileError::InvalidInput {
                path: request.source.clone(),
                message: "gif output only accepts a quality preset".to_owned(),
            });
        }
        // 其余组合(JPEG/PNG/TIFF/BMP/ICO 的一切质量、无损目标)都归 image crate 引擎。
        (
            ImageTargetFormat::Jpeg
            | ImageTargetFormat::Png
            | ImageTargetFormat::Tiff
            | ImageTargetFormat::Bmp
            | ImageTargetFormat::Ico,
            _,
        ) => {
            return Err(FileError::InvalidInput {
                path: request.source.clone(),
                message: "this target is handled by the image crate engine".to_owned(),
            })
        }
    };

    run_image_encode(request, output, format, parameter, ffmpeg_command, controls).await
}

/// 体积模式:在编码参数域内二分,寻找不超目标的最大质量;压不到时以极限参数交付。
/// WebP 的参数体积单调递增(satisfies 在高端成立),AVIF 的 crf 相反,各自处理方向。
async fn encode_image_towards_target(
    request: &ConversionRequest,
    output: &Path,
    format: ImageTargetFormat,
    upper_bound_parameter: ImageEncodingParameter,
    ffmpeg_command: &str,
    controls: &FileOperationControls,
) -> Result<u64, FileError> {
    let QualitySpec::TargetBytes(target_bytes) = request.quality else {
        return Err(FileError::InvalidInput {
            path: request.source.clone(),
            message: "target search requires a target size".to_owned(),
        });
    };

    // 试编的写在旁边自己的目录里，达标的才换成输出，输出任何时候都是完整的一次编码。
    let probes = directory_beside(output, ".bennu-probe-")?;
    let probe = probes
        .path()
        .join(output.file_name().expect("占位的输出文件都有名字"));
    let promote = || {
        std::fs::rename(&probe, output).map_err(|error| FileError::Convert {
            path: output.to_path_buf(),
            message: format!("could not keep the encoded image: {error}"),
        })
    };

    // 快路径:最优参数已达标则无需二分。
    controls.checkpoint_now()?;
    let top_bytes = run_image_encode(
        request,
        &probe,
        format,
        upper_bound_parameter,
        ffmpeg_command,
        controls,
    )
    .await?;
    if output_satisfies_target(top_bytes, target_bytes) {
        promote()?;
        return Ok(top_bytes);
    }

    let (mut low, mut high) = upper_bound_parameter.search_bounds();
    // 上界已验证不满足,域收缩到上界以下。
    high = high.saturating_sub(1);
    let mut best_bytes = None;
    for _ in 0..IMAGE_TARGET_SEARCH_ROUNDS {
        controls.checkpoint_now()?;
        if low > high {
            break;
        }
        let mid = low + (high - low) / 2;
        let parameter = upper_bound_parameter.with_scalar(mid);
        let bytes =
            run_image_encode(request, &probe, format, parameter, ffmpeg_command, controls).await?;
        let satisfies = output_satisfies_target(bytes, target_bytes);
        // quality 型参数体积越大:满足后向上找;crf 型相反,满足后向下找。
        let quality_direction = parameter.is_quality_direction();
        if satisfies {
            promote()?;
            best_bytes = Some(bytes);
        }
        if quality_direction {
            if satisfies {
                low = mid + 1;
            } else {
                high = mid.saturating_sub(1);
            }
        } else if satisfies {
            high = mid.saturating_sub(1);
        } else {
            low = mid + 1;
        }
    }

    if let Some(best_bytes) = best_bytes {
        return Ok(best_bytes);
    }
    // 全域不满足:交付极限质量(quality 型最低 0,crf 型最高 63)。
    let smallest = match upper_bound_parameter {
        ImageEncodingParameter::EncoderQuality(_) => ImageEncodingParameter::EncoderQuality(0),
        ImageEncodingParameter::AvifCrf(_) => ImageEncodingParameter::AvifCrf(63),
    };
    run_image_encode(request, output, format, smallest, ffmpeg_command, controls).await
}

/// 输出旁边一个独占的隐藏目录，用完连里面的一起删。
fn directory_beside(output: &Path, prefix: &str) -> Result<tempfile::TempDir, FileError> {
    let parent = output.parent().expect("占位的输出文件总在某个目录里");
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(parent)
        .map_err(|error| FileError::Convert {
            path: parent.to_path_buf(),
            message: format!("could not create a temporary directory: {error}"),
        })
}

async fn run_image_encode(
    request: &ConversionRequest,
    output: &Path,
    format: ImageTargetFormat,
    parameter: ImageEncodingParameter,
    ffmpeg_command: &str,
    controls: &FileOperationControls,
) -> Result<u64, FileError> {
    let encode = ImageEncode { format, parameter };
    let args = image_command(request, encode, output)?;
    run_ffmpeg(ffmpeg_command, &args, &request.source, controls).await?;
    output_file_byte_count(output).await
}

async fn convert_video_format(
    request: &ConversionRequest,
    output: &Path,
    format: VideoTargetFormat,
    ffmpeg_command: &str,
    controls: &FileOperationControls,
) -> Result<u64, FileError> {
    if format == VideoTargetFormat::Gif {
        let args = gif_command(request, output)?;
        run_ffmpeg(ffmpeg_command, &args, &request.source, controls).await?;
        return output_file_byte_count(output).await;
    }
    let facts = media_facts(&request.source).await;
    let picture = facts.as_ref().and_then(|facts| facts.picture.as_ref());
    let encode = VideoEncode {
        request,
        format,
        rate: resolve_targeted_rate(request, targeted_duration(request, facts.as_ref())?)?,
        picture,
    };
    let mut routes = VecDeque::from(picture_routes(request, format, picture)?);
    loop {
        let route = routes.pop_front().expect("最后一条路的结果直接返回了");
        controls.checkpoint_now()?;
        let encoded = encode_video_along(route, encode, output, ffmpeg_command, controls).await;
        match encoded {
            Ok(byte_count) => {
                let QualitySpec::TargetBytes(target_bytes) = request.quality else {
                    return Ok(byte_count);
                };
                if output_reaches_target(byte_count, target_bytes) {
                    return Ok(byte_count);
                }
                // 显卡控制码率没有 CPU 准，难编的片子会超出一截。
                routes.retain(|route| matches!(route, PictureRoute::Cpu(_)));
                if routes.is_empty() {
                    return Ok(byte_count);
                }
                tracing::info!(source = %request.source.display(), byte_count, target_bytes, "graphics card encode missed the target size, encoding on the CPU");
            }
            Err(error @ FileError::Convert { .. }) if !routes.is_empty() => {
                tracing::warn!(source = %request.source.display(), %error, ?route, "video encode failed, trying the next way");
            }
            Err(error) => return Err(error),
        }
    }
}

async fn encode_video_along(
    route: PictureRoute<'_>,
    encode: VideoEncode<'_>,
    output: &Path,
    ffmpeg_command: &str,
    controls: &FileOperationControls,
) -> Result<u64, FileError> {
    let pass_directory = needs_two_passes(encode.request, encode.rate)
        .then(|| directory_beside(output, ".bennu-pass-"))
        .transpose()?;
    let pass_log = pass_directory
        .as_ref()
        .map(|directory| directory.path().join("pass"));
    for args in video_commands(encode, route, pass_log.as_deref(), output) {
        controls.checkpoint_now()?;
        run_ffmpeg(ffmpeg_command, &args, &encode.request.source, controls).await?;
    }
    output_file_byte_count(output).await
}

async fn convert_audio_format(
    request: &ConversionRequest,
    output: &Path,
    format: AudioTargetFormat,
    ffmpeg_command: &str,
    controls: &FileOperationControls,
) -> Result<u64, FileError> {
    if !request.encoders.supports_audio(format) {
        return Err(FileError::Convert {
            path: request.source.clone(),
            message: format!("ffmpeg lacks the encoder required for {format:?} output"),
        });
    }
    let facts = match request.quality {
        QualitySpec::TargetBytes(_) => media_facts(&request.source).await,
        QualitySpec::Preset(_) | QualitySpec::Lossless => None,
    };
    let rate = resolve_targeted_rate(request, targeted_duration(request, facts.as_ref())?)?;

    let args = audio_command(request, format, rate, output)?;
    if let Err(error) = run_ffmpeg(ffmpeg_command, &args, &request.source, controls).await {
        return Err(explain_audio_failure(request, error).await);
    }
    output_file_byte_count(output).await
}

/// 视频里没有声音时 ffmpeg 只会说“输出里没有流”;失败后才查一次音轨,
/// 成功的转换不多跑 ffprobe。查不了(没有 ffprobe)就保留 ffmpeg 原话。
async fn explain_audio_failure(request: &ConversionRequest, error: FileError) -> FileError {
    if !matches!(error, FileError::Convert { .. }) {
        return error;
    }
    match has_audio_stream(&request.source).await {
        Some(false) => FileError::NoAudioTrack {
            path: request.source.clone(),
        },
        _ => error,
    }
}

/// 体积模式按截取后的那段时长估码率;其它模式不用时长。
fn targeted_duration(
    request: &ConversionRequest,
    facts: Option<&MediaFacts>,
) -> Result<Option<Duration>, FileError> {
    if !matches!(request.quality, QualitySpec::TargetBytes(_)) {
        return Ok(None);
    }
    let total = facts
        .and_then(|facts| facts.duration)
        .ok_or_else(|| FileError::Convert {
            path: request.source.clone(),
            message: "could not read media duration for target size mode".to_owned(),
        })?;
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

async fn run_ffmpeg(
    ffmpeg_command: &str,
    args: &[String],
    error_path: &Path,
    controls: &FileOperationControls,
) -> Result<(), FileError> {
    let mut child = tool_confinement::file_operation_command(ffmpeg_command)
        .args(args)
        .env(CUDA_IN_PCI_ORDER.0, CUDA_IN_PCI_ORDER.1)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| FileError::Convert {
            path: error_path.to_path_buf(),
            message: format!("could not start ffmpeg: {error}"),
        })?;

    // stderr 必须持续排水直到 EOF,否则子进程可能因管道写满而阻塞。
    let mut stderr_tail = child
        .stderr
        .take()
        .map(|stderr| tokio::spawn(drain_stderr_tail(stderr)));
    let cancel_token = controls.cancellation_token();

    let wait_result;
    tokio::select! {
        _ = cancel_token.cancelled() => {
            // kill_on_drop 兜底,显式 kill 让 ffmpeg 立即退出。
            let _ = child.kill().await;
            wait_result = Err(FileError::Cancelled);
        }
        status = child.wait() => {
            wait_result = match status {
                Ok(status) if status.success() => Ok(()),
                Ok(status) => {
                    let tail = take_stderr_tail(&mut stderr_tail).await;
                    Err(FileError::Convert {
                        path: error_path.to_path_buf(),
                        message: format!("ffmpeg exited with {status}: {}", tail.trim()),
                    })
                }
                Err(error) => Err(FileError::Convert {
                    path: error_path.to_path_buf(),
                    message: format!("could not wait for ffmpeg: {error}"),
                }),
            };
        }
    }
    wait_result
}

async fn take_stderr_tail(stderr_tail: &mut Option<tokio::task::JoinHandle<String>>) -> String {
    match stderr_tail.take() {
        Some(task) => task.await.unwrap_or_default(),
        None => String::new(),
    }
}

/// 有界 stderr 排水:尾部保留量之外继续丢弃,直到 EOF,避免管道背压死锁。
async fn drain_stderr_tail(
    mut stderr: impl tokio::io::AsyncRead + Unpin + Send + 'static,
) -> String {
    let mut tail = String::new();
    let mut buffer = [0u8; 4096];
    loop {
        match stderr.read(&mut buffer).await {
            Ok(0) => break,
            Ok(read) => {
                tail.push_str(&String::from_utf8_lossy(&buffer[..read]));
                if tail.len() > CHILD_STDERR_TAIL_LIMIT {
                    let keep_from = tail.len() - CHILD_STDERR_TAIL_LIMIT;
                    tail = tail.split_off(keep_from);
                }
            }
            Err(_) => break,
        }
    }
    tail
}

async fn output_file_byte_count(output: &Path) -> Result<u64, FileError> {
    let metadata = tokio::fs::metadata(output)
        .await
        .map_err(|error| FileError::Convert {
            path: output.to_path_buf(),
            message: format!("converted output is missing: {error}"),
        })?;
    Ok(metadata.len())
}
