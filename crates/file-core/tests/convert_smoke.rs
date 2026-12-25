#![allow(
    clippy::disallowed_methods,
    reason = "测试只解自己造的、自己产出的文件"
)]
// 真实 ffmpeg 冒烟:仅当系统存在 ffmpeg 时运行,覆盖体积模式与视频转码的端到端路径。
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use file_core::{
    available_conversion_encoders, convert_file_with_controls, ConversionRequest, ConversionTarget,
    ExtraArgs, FileOperationControls, ImageTargetFormat, MediaEdits, QualitySpec, ResizeSpec,
    TrimRange, VideoRotation, VideoSound, VideoTargetFormat,
};
use tokio_util::sync::CancellationToken;

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn controls() -> FileOperationControls {
    FileOperationControls::running(CancellationToken::new())
}

fn write_test_png(directory: &Path, name: &str, size: u32) -> PathBuf {
    let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(size, size, |x, y| {
        image::Rgb([
            (x * 11 % 256) as u8,
            (y * 17 % 256) as u8,
            ((x * y) % 256) as u8,
        ])
    }));
    let path = directory.join(name);
    image
        .save_with_format(&path, image::ImageFormat::Png)
        .expect("write png");
    path
}

fn write_test_video(directory: &Path, name: &str) -> PathBuf {
    let path = directory.join(name);
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x240:rate=15",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&path)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "generate test video");
    path
}

fn video_dimensions(path: &Path) -> (u32, u32) {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("spawn ffprobe");
    let text = String::from_utf8(output.stdout).expect("utf8");
    let (width, height) = text.trim().split_once(',').expect("width,height");
    (
        width.parse().expect("width"),
        height.parse().expect("height"),
    )
}

fn write_test_video_with_sound(directory: &Path, name: &str) -> PathBuf {
    let path = directory.join(name);
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x240:rate=15",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-shortest",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ])
        .arg(&path)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "generate test video with sound");
    path
}

fn audio_stream_count(path: &Path) -> usize {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=index",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("spawn ffprobe");
    String::from_utf8_lossy(&output.stdout).lines().count()
}

async fn clip_request(
    source: PathBuf,
    target: ConversionTarget,
    edits: MediaEdits,
) -> ConversionRequest {
    ConversionRequest {
        source,
        target,
        quality: QualitySpec::Preset(file_core::ConversionQualityPreset::Low),
        resize: ResizeSpec::Keep,
        fps_override: None,
        audio_channels: file_core::AudioChannelSpec::Keep,
        edits,
        photo_metadata: file_core::PhotoMetadata::Keep,
        output: file_core::OutputLocation::BesideSource,
        tuning: Default::default(),
        encoders: available_conversion_encoders().await,
    }
}

#[tokio::test]
async fn video_edits_trim_rotate_and_drop_sound() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = write_test_video_with_sound(directory.path(), "clip.mkv");
    let edits = MediaEdits {
        trim: TrimRange {
            start: Some(Duration::from_millis(500)),
            end: Some(Duration::from_millis(1500)),
        },
        rotation: VideoRotation::Clockwise,
        sound: VideoSound::Remove,
    };
    let converted = convert_file_with_controls(
        clip_request(
            source,
            ConversionTarget::Video(VideoTargetFormat::Mp4H264),
            edits,
        )
        .await,
        &controls(),
    )
    .await
    .expect("edited video converts");

    assert_eq!(video_dimensions(&converted.output), (240, 320));
    assert_eq!(audio_stream_count(&converted.output), 0);
    let duration = file_core::media_facts(&converted.output)
        .await
        .and_then(|facts| facts.duration)
        .expect("duration");
    assert!(
        (0.8..1.3).contains(&duration.as_secs_f64()),
        "trimmed to about one second, got {duration:?}"
    );
}

#[tokio::test]
async fn sound_is_extracted_from_videos_and_missing_sound_is_named() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let with_sound = write_test_video_with_sound(directory.path(), "talk.mkv");
    let mp3 = ConversionTarget::Audio(file_core::AudioTargetFormat::Mp3);
    let converted = convert_file_with_controls(
        clip_request(with_sound, mp3, MediaEdits::default()).await,
        &controls(),
    )
    .await
    .expect("sound extracts");
    assert_eq!(converted.output, directory.path().join("talk.mp3"));
    assert_eq!(audio_stream_count(&converted.output), 1);

    let silent = write_test_video(directory.path(), "silent.mp4");
    let error = convert_file_with_controls(
        clip_request(silent.clone(), mp3, MediaEdits::default()).await,
        &controls(),
    )
    .await
    .expect_err("a silent video has nothing to extract");
    assert!(
        matches!(&error, file_core::FileError::NoAudioTrack { path } if *path == silent),
        "{error:?}"
    );
}

#[tokio::test]
async fn ffmpeg_long_edge_caps_images_and_videos_without_upscaling() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let portrait = directory.path().join("portrait.png");
    image::DynamicImage::new_rgb8(300, 400)
        .save_with_format(&portrait, image::ImageFormat::Png)
        .expect("write png");
    let image_request = ConversionRequest {
        source: portrait,
        target: ConversionTarget::Image(ImageTargetFormat::Webp),
        quality: QualitySpec::Preset(file_core::ConversionQualityPreset::Medium),
        resize: ResizeSpec::LongEdge(100),
        fps_override: None,
        audio_channels: file_core::AudioChannelSpec::Keep,
        edits: file_core::MediaEdits::default(),
        photo_metadata: file_core::PhotoMetadata::Keep,
        output: file_core::OutputLocation::BesideSource,
        tuning: Default::default(),
        encoders: available_conversion_encoders().await,
    };
    let converted = convert_file_with_controls(image_request, &controls())
        .await
        .expect("webp convert succeeds");
    let decoded = image::open(&converted.output).expect("decode webp");
    assert_eq!((decoded.width(), decoded.height()), (76, 100));

    let source = write_test_video(directory.path(), "clip.mp4");
    for (long_edge, expected) in [(161, (160, 120)), (1920, (320, 240))] {
        let request = ConversionRequest {
            source: source.clone(),
            target: ConversionTarget::Video(VideoTargetFormat::Mp4H264),
            quality: QualitySpec::Preset(file_core::ConversionQualityPreset::Low),
            resize: ResizeSpec::LongEdge(long_edge),
            fps_override: None,
            audio_channels: file_core::AudioChannelSpec::Keep,
            edits: file_core::MediaEdits::default(),
            photo_metadata: file_core::PhotoMetadata::Keep,
            output: file_core::OutputLocation::BesideSource,
            tuning: Default::default(),
            encoders: available_conversion_encoders().await,
        };
        let converted = convert_file_with_controls(request, &controls())
            .await
            .expect("video convert succeeds");
        assert_eq!(video_dimensions(&converted.output), expected, "{long_edge}");
    }
}

/// ffmpeg 把图片路径里的 `%d` 当编号模板：读成别的文件、写到别的名字上。
#[tokio::test]
async fn a_percent_sign_in_a_path_is_only_a_character() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let folder = directory.path().join("100%done");
    std::fs::create_dir(&folder).unwrap();
    let source = write_test_png(&folder, "photo%d.png", 64);
    write_test_png(&folder, "photo1.png", 32);
    let encoders = available_conversion_encoders().await;
    for format in [
        ImageTargetFormat::Webp,
        ImageTargetFormat::Avif,
        ImageTargetFormat::Jxl,
        ImageTargetFormat::Gif,
    ] {
        if !encoders.supports_lossy_image(format) {
            continue;
        }
        let taken = folder.join(format!("photo1.{}", format.extension()));
        std::fs::write(&taken, "someone else's").unwrap();
        let mut qualities = vec![QualitySpec::Preset(file_core::ConversionQualityPreset::Low)];
        if format != ImageTargetFormat::Gif {
            qualities.push(QualitySpec::TargetBytes(100 * 1024));
        }
        for quality in qualities {
            let mut request = clip_request(
                source.clone(),
                ConversionTarget::Image(format),
                MediaEdits::default(),
            )
            .await;
            request.quality = quality;
            let converted = convert_file_with_controls(request, &controls())
                .await
                .unwrap_or_else(|error| panic!("{format:?}: {error}"));
            assert_eq!(converted.output.parent(), Some(folder.as_path()));
            assert_eq!(video_dimensions(&converted.output), (64, 64), "{format:?}");
        }
        assert_eq!(std::fs::read_to_string(&taken).unwrap(), "someone else's");
    }
    let leftovers = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.as_encoded_bytes().starts_with(b"."))
        .collect::<Vec<_>>();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[tokio::test]
async fn png_to_webp_target_size_converges() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = write_test_png(directory.path(), "photo.png", 512);

    let request = ConversionRequest {
        source,
        target: ConversionTarget::Image(ImageTargetFormat::Webp),
        quality: QualitySpec::TargetBytes(20 * 1024),
        resize: ResizeSpec::Keep,
        fps_override: None,
        audio_channels: file_core::AudioChannelSpec::Keep,
        edits: file_core::MediaEdits::default(),
        photo_metadata: file_core::PhotoMetadata::Keep,
        output: file_core::OutputLocation::BesideSource,
        tuning: Default::default(),
        encoders: available_conversion_encoders().await,
    };
    let converted = convert_file_with_controls(request, &controls())
        .await
        .expect("convert succeeds");
    assert!(
        converted.byte_count <= 22 * 1024,
        "webp output {} exceeds target",
        converted.byte_count
    );
    assert!(converted.reached_target);
}

#[tokio::test]
async fn mp4_quality_and_resize_conversion() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = write_test_video(directory.path(), "clip.mp4");

    let request = ConversionRequest {
        source: source.clone(),
        target: ConversionTarget::Video(VideoTargetFormat::WebmVp9),
        quality: QualitySpec::Preset(file_core::ConversionQualityPreset::Medium),
        resize: ResizeSpec::LongEdge(160),
        fps_override: Some(10),
        audio_channels: file_core::AudioChannelSpec::Keep,
        edits: file_core::MediaEdits::default(),
        photo_metadata: file_core::PhotoMetadata::Keep,
        output: file_core::OutputLocation::BesideSource,
        tuning: Default::default(),
        encoders: available_conversion_encoders().await,
    };
    let converted = convert_file_with_controls(request, &controls())
        .await
        .expect("convert succeeds");
    assert!(converted.byte_count > 0);
    assert_eq!(converted.output, directory.path().join("clip.webm"));
}

#[tokio::test]
async fn mp4_target_size_estimates_bitrate() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = write_test_video(directory.path(), "clip.mp4");

    let request = ConversionRequest {
        source,
        target: ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        quality: QualitySpec::TargetBytes(200 * 1024),
        resize: ResizeSpec::Keep,
        fps_override: None,
        audio_channels: file_core::AudioChannelSpec::Keep,
        edits: file_core::MediaEdits::default(),
        photo_metadata: file_core::PhotoMetadata::Keep,
        output: file_core::OutputLocation::BesideSource,
        tuning: Default::default(),
        encoders: available_conversion_encoders().await,
    };
    let converted = convert_file_with_controls(request, &controls())
        .await
        .expect("convert succeeds");
    assert!(
        converted.byte_count <= 220 * 1024,
        "mp4 output {} exceeds target tolerance",
        converted.byte_count
    );
}

#[tokio::test]
async fn duration_probe_reads_test_video() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = write_test_video(directory.path(), "clip.mp4");
    let duration = file_core::media_facts(&source)
        .await
        .and_then(|facts| facts.duration)
        .expect("duration");
    assert!(
        (duration - Duration::from_secs_f64(2.0))
            .as_secs_f64()
            .abs()
            < 0.2
    );
}

#[tokio::test]
async fn png_to_gif_palette_conversion() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = write_test_png(directory.path(), "frame.png", 200);

    let request = ConversionRequest {
        source,
        target: ConversionTarget::Image(ImageTargetFormat::Gif),
        quality: file_core::QualitySpec::Preset(file_core::ConversionQualityPreset::Medium),
        resize: ResizeSpec::Keep,
        fps_override: None,
        audio_channels: file_core::AudioChannelSpec::Keep,
        edits: file_core::MediaEdits::default(),
        photo_metadata: file_core::PhotoMetadata::Keep,
        output: file_core::OutputLocation::BesideSource,
        tuning: Default::default(),
        encoders: available_conversion_encoders().await,
    };
    let converted = convert_file_with_controls(request, &controls())
        .await
        .expect("gif convert succeeds");
    assert!(converted.byte_count > 0);
    assert_eq!(converted.output, directory.path().join("frame.gif"));
}

#[tokio::test]
async fn mp4_to_gif_uses_palette_chain() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = write_test_video(directory.path(), "clip.mp4");

    let request = ConversionRequest {
        source,
        target: ConversionTarget::Video(VideoTargetFormat::Gif),
        quality: file_core::QualitySpec::Preset(file_core::ConversionQualityPreset::Medium),
        resize: ResizeSpec::LongEdge(320),
        fps_override: None,
        audio_channels: file_core::AudioChannelSpec::Keep,
        edits: file_core::MediaEdits::default(),
        photo_metadata: file_core::PhotoMetadata::Keep,
        output: file_core::OutputLocation::BesideSource,
        tuning: Default::default(),
        encoders: available_conversion_encoders().await,
    };
    let converted = convert_file_with_controls(request, &controls())
        .await
        .expect("video gif convert succeeds");
    assert!(converted.byte_count > 0);
}

#[tokio::test]
async fn mp4_to_avi_mpeg4_conversion() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = write_test_video(directory.path(), "clip.mp4");

    let request = ConversionRequest {
        source,
        target: ConversionTarget::Video(VideoTargetFormat::AviMpeg4),
        quality: file_core::QualitySpec::Preset(file_core::ConversionQualityPreset::Medium),
        resize: ResizeSpec::Keep,
        fps_override: None,
        audio_channels: file_core::AudioChannelSpec::Keep,
        edits: file_core::MediaEdits::default(),
        photo_metadata: file_core::PhotoMetadata::Keep,
        output: file_core::OutputLocation::BesideSource,
        tuning: Default::default(),
        encoders: available_conversion_encoders().await,
    };
    let converted = convert_file_with_controls(request, &controls())
        .await
        .expect("avi convert succeeds");
    assert!(converted.byte_count > 0);
    assert_eq!(converted.output, directory.path().join("clip.avi"));
}

#[tokio::test]
async fn wav_to_m4a_conversion() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = directory.path().join("tone.wav");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
        ])
        .arg(&source)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "generate test wav");

    let request = ConversionRequest {
        source,
        target: ConversionTarget::Audio(file_core::AudioTargetFormat::M4a),
        quality: file_core::QualitySpec::Preset(file_core::ConversionQualityPreset::High),
        resize: ResizeSpec::Keep,
        fps_override: None,
        audio_channels: file_core::AudioChannelSpec::Keep,
        edits: file_core::MediaEdits::default(),
        photo_metadata: file_core::PhotoMetadata::Keep,
        output: file_core::OutputLocation::BesideSource,
        tuning: Default::default(),
        encoders: available_conversion_encoders().await,
    };
    let converted = convert_file_with_controls(request, &controls())
        .await
        .expect("m4a convert succeeds");
    assert!(converted.byte_count > 0);
}

/// 编到一半时正式的名字还没有：被杀掉也不会有半截文件冒充转好的。取消后什么都不留。
#[tokio::test]
async fn an_unfinished_conversion_never_has_the_final_name() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = write_test_video(directory.path(), "clip.mkv");
    let mut request = clip_request(
        source,
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        MediaEdits::default(),
    )
    .await;
    // 一直读同一段，自己不会编完。
    request.tuning.extra_args = ExtraArgs::parse("-vf loop=loop=-1:size=10").expect("extra args");
    let cancel = CancellationToken::new();
    let controls = FileOperationControls::running(cancel.clone());
    let converting =
        tokio::spawn(async move { convert_file_with_controls(request, &controls).await });
    let names = || {
        std::fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>()
    };
    let workspace = loop {
        assert!(!converting.is_finished(), "{:?}", converting.await);
        if let Some(name) = names()
            .into_iter()
            .find(|name| name.starts_with(".bennu-convert-"))
        {
            break directory.path().join(name);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    while !std::fs::metadata(workspace.join("converted.mp4")).is_ok_and(|file| file.len() > 0) {
        assert!(!converting.is_finished(), "{:?}", converting.await);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(!names().contains(&"clip.mp4".to_owned()));

    cancel.cancel();
    assert!(matches!(
        converting.await.unwrap(),
        Err(file_core::FileError::Cancelled)
    ));
    assert_eq!(names(), ["clip.mkv"]);
}

/// 视频是别人给的：ffmpeg 只写得进这次转换自己的目录，别处一个字节都动不了。
#[tokio::test]
async fn ffmpeg_can_only_write_its_own_output() {
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let source = write_test_video(directory.path(), "clip.mkv");
    let mut request = clip_request(
        source,
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        MediaEdits::default(),
    )
    .await;
    let elsewhere = directory.path().join("elsewhere.txt");
    std::fs::write(&elsewhere, "precious").unwrap();
    let writing_filter = format!("-vf metadata=mode=print:file={}", elsewhere.display());
    request.tuning.extra_args = ExtraArgs::parse(&writing_filter).expect("extra args");

    convert_file_with_controls(request, &controls())
        .await
        .expect_err("writing elsewhere is refused");
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "precious");
}

/// 老硬盘上的文件夹名可能不是 UTF-8，照样转得了。
#[tokio::test]
async fn folders_whose_names_are_not_utf8_convert_too() {
    use std::os::unix::ffi::OsStrExt;
    if !ffmpeg_available() {
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let folder = directory
        .path()
        .join(std::ffi::OsStr::from_bytes(b"\xd5\xd5\xc6\xac"));
    std::fs::create_dir(&folder).unwrap();
    let request = clip_request(
        write_test_png(&folder, "photo.png", 32),
        ConversionTarget::Image(ImageTargetFormat::Webp),
        MediaEdits::default(),
    )
    .await;
    let converted = convert_file_with_controls(request, &controls())
        .await
        .expect("convert");
    assert_eq!(converted.output, folder.join("photo.webp"));
}
