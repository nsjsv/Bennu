use super::*;

fn source_path() -> PathBuf {
    PathBuf::from("/tmp/convert-tests/photo.png")
}

fn base_request(target: ConversionTarget, quality: QualitySpec) -> ConversionRequest {
    ConversionRequest {
        source: source_path(),
        target,
        quality,
        resize: ResizeSpec::Keep,
        fps_override: None,
        audio_channels: AudioChannelSpec::Keep,
        edits: MediaEdits::default(),
        photo_metadata: PhotoMetadata::Keep,
        output: OutputLocation::BesideSource,
        tuning: Default::default(),
        encoders: ConversionEncoderAvailability::unavailable(),
    }
}

#[test]
fn jpeg_accepts_preset_and_target_size_only() {
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Image(ImageTargetFormat::Jpeg),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    ))
    .is_ok());
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Image(ImageTargetFormat::Jpeg),
        QualitySpec::TargetBytes(500 * 1024),
    ))
    .is_ok());
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Image(ImageTargetFormat::Jpeg),
        QualitySpec::Lossless,
    ))
    .is_err());
}

#[test]
fn png_rejects_quality_levels() {
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Image(ImageTargetFormat::Png),
        QualitySpec::Lossless,
    ))
    .is_ok());
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Image(ImageTargetFormat::Png),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    ))
    .is_err());
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Image(ImageTargetFormat::Png),
        QualitySpec::TargetBytes(1024),
    ))
    .is_err());
}

#[test]
fn svg_sources_are_rejected() {
    let mut request = base_request(
        ConversionTarget::Image(ImageTargetFormat::Png),
        QualitySpec::Lossless,
    );
    request.source = PathBuf::from("/tmp/convert-tests/logo.svg");
    assert!(validate_conversion_request(&request).is_err());
}

#[test]
fn lossless_audio_only_accepts_lossless() {
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Audio(AudioTargetFormat::Flac),
        QualitySpec::Lossless,
    ))
    .is_ok());
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Audio(AudioTargetFormat::Flac),
        QualitySpec::TargetBytes(1024),
    ))
    .is_err());
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Audio(AudioTargetFormat::Flac),
        QualitySpec::Preset(ConversionQualityPreset::High),
    ))
    .is_err());
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Audio(AudioTargetFormat::Mp3),
        QualitySpec::Lossless,
    ))
    .is_err());
}

#[test]
fn zero_target_size_is_rejected() {
    assert!(validate_conversion_request(&base_request(
        ConversionTarget::Image(ImageTargetFormat::Jpeg),
        QualitySpec::TargetBytes(0),
    ))
    .is_err());
}

#[test]
fn resize_bounds_are_validated() {
    let mut request = base_request(
        ConversionTarget::Image(ImageTargetFormat::Jpeg),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    request.resize = ResizeSpec::Percent(0);
    assert!(validate_conversion_request(&request).is_err());
    request.resize = ResizeSpec::Percent(100);
    assert!(validate_conversion_request(&request).is_ok());
    request.resize = ResizeSpec::LongEdge(0);
    assert!(validate_conversion_request(&request).is_err());
    request.resize = ResizeSpec::LongEdge(1920);
    assert!(validate_conversion_request(&request).is_ok());
}

#[test]
fn video_rejects_zero_fps_and_lossless() {
    let mut request = base_request(
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    request.fps_override = Some(0);
    assert!(validate_conversion_request(&request).is_err());
    request.fps_override = Some(30);
    assert!(validate_conversion_request(&request).is_ok());
    request.quality = QualitySpec::Lossless;
    assert!(validate_conversion_request(&request).is_err());
}

#[test]
fn gif_video_only_accepts_presets() {
    let mut request = base_request(
        ConversionTarget::Video(VideoTargetFormat::Gif),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    assert!(validate_conversion_request(&request).is_ok());
    request.quality = QualitySpec::TargetBytes(1024);
    assert!(validate_conversion_request(&request).is_err());
}

#[test]
fn new_lossless_targets_only_accept_lossless() {
    for format in [
        ImageTargetFormat::Tiff,
        ImageTargetFormat::Bmp,
        ImageTargetFormat::Ico,
    ] {
        let mut request = base_request(ConversionTarget::Image(format), QualitySpec::Lossless);
        assert!(validate_conversion_request(&request).is_ok(), "{format:?}");
        request.quality = QualitySpec::Preset(ConversionQualityPreset::Medium);
        assert!(validate_conversion_request(&request).is_err(), "{format:?}");
        request.quality = QualitySpec::TargetBytes(4096);
        assert!(validate_conversion_request(&request).is_err(), "{format:?}");
    }
}

#[test]
fn wav_audio_only_accepts_lossless() {
    let mut request = base_request(
        ConversionTarget::Audio(AudioTargetFormat::Wav),
        QualitySpec::Lossless,
    );
    assert!(validate_conversion_request(&request).is_ok());
    request.quality = QualitySpec::Preset(ConversionQualityPreset::High);
    assert!(validate_conversion_request(&request).is_err());
    request.quality = QualitySpec::TargetBytes(1024);
    assert!(validate_conversion_request(&request).is_err());
}

#[test]
fn output_reaches_target_within_tolerance() {
    assert!(output_reaches_target(500 * 1024, 500 * 1024));
    assert!(output_reaches_target(540 * 1024, 500 * 1024));
    assert!(!output_reaches_target(560 * 1024, 500 * 1024));
    assert!(output_satisfies_target(499_999, 500_000));
}

fn files_in(directory: &Path) -> Vec<String> {
    let mut names = std::fs::read_dir(directory)
        .expect("list")
        .map(|entry| entry.expect("entry").file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// 转好的放进选的文件夹（没有就建），名字被占了就顺延，占着的那个一个字节都不动。
#[tokio::test]
async fn a_converted_file_takes_a_free_name_in_the_chosen_folder() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut request = base_request(
        ConversionTarget::Image(ImageTargetFormat::Jpeg),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    request.source = directory.path().join("photo.png");
    image::RgbImage::new(8, 8).save(&request.source).unwrap();
    let chosen = directory.path().join("converted/2026");
    request.output = OutputLocation::Directory(chosen.clone());
    std::fs::create_dir_all(&chosen).unwrap();
    std::fs::write(chosen.join("photo.jpg"), "someone else's").unwrap();
    let controls = FileOperationControls::running(tokio_util::sync::CancellationToken::new());

    let converted = convert_file_with_controls(request.clone(), &controls)
        .await
        .expect("convert");
    assert_eq!(converted.output, chosen.join("photo 2.jpg"));
    assert_eq!(
        std::fs::metadata(&converted.output).unwrap().len(),
        converted.byte_count
    );
    assert_eq!(files_in(&chosen), ["photo 2.jpg", "photo.jpg"]);
    assert_eq!(
        std::fs::read(chosen.join("photo.jpg")).unwrap(),
        b"someone else's"
    );

    let new_folder = directory.path().join("not/there/yet");
    request.output = OutputLocation::Directory(new_folder.clone());
    convert_file_with_controls(request, &controls)
        .await
        .expect("convert");
    assert_eq!(files_in(&new_folder), ["photo.jpg"]);
}

#[test]
fn a_longer_extension_still_fits_the_file_system() {
    let mut request = base_request(
        ConversionTarget::Video(VideoTargetFormat::WebmVp9),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    request.source = PathBuf::from(format!("/clips/{}.ts", "字".repeat(84)));
    let (directory, name) = output_place(&request).unwrap();
    assert_eq!(directory, Path::new("/clips"));
    assert_eq!(name, format!("{}.webm", "字".repeat(83)).as_str());
}

/// 没转成时什么都不留下，说的是用户认得的那个源文件。
#[tokio::test]
async fn a_failed_conversion_leaves_nothing_and_names_the_source() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut request = base_request(
        ConversionTarget::Audio(AudioTargetFormat::Mp3),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    request.source = directory.path().join("100%d.mp4");
    std::fs::write(&request.source, b"not a real video").expect("write source");
    request.encoders = ConversionEncoderAvailability::from_encoder_names(["libmp3lame"]);
    let controls = FileOperationControls::running(tokio_util::sync::CancellationToken::new());

    let error = convert_file_with_controls(request.clone(), &controls)
        .await
        .expect_err("invalid input must fail");
    // 说得出是文件坏了，不把 ffmpeg 的话贴给人看。
    let FileError::DamagedMedia { path } = error else {
        panic!("{error}");
    };
    assert_eq!(path, request.source);
    assert_eq!(files_in(directory.path()), ["100%d.mp4"]);
}

/// 探测时好好的显卡，真转换时不一定行（画面太大、别的程序占满了）：没点名要它就换 CPU，点了名就报错。
#[tokio::test]
async fn a_card_that_fails_leaves_the_video_to_the_cpu_unless_it_was_asked_for() {
    let directory = tempfile::tempdir().expect("tempdir");
    let source = directory.path().join("clip.mkv");
    let generated = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .args(["testsrc2=duration=0.5:size=192x160:rate=10", "-c:v", "ffv1"])
        .arg(&source)
        .status()
        .expect("spawn ffmpeg");
    assert!(generated.success());
    let broken_card = card::CardEncoding::new(
        display_renderer::VideoCard::Vaapi {
            render_node: PathBuf::from("/dev/null"),
        },
        vec![(VideoEncoder::H264Vaapi, card::EncodingUnit::Main)],
    );
    let mut request = base_request(
        ConversionTarget::Video(VideoTargetFormat::Mp4H264),
        QualitySpec::Preset(ConversionQualityPreset::Medium),
    );
    request.source = source.clone();
    request.encoders =
        ConversionEncoderAvailability::from_encoder_names(["libx264"]).with_card(broken_card);
    let controls = FileOperationControls::running(tokio_util::sync::CancellationToken::new());
    let converted = convert_file_with_controls(request.clone(), &controls)
        .await
        .expect("the CPU takes over");
    assert!(converted.byte_count > 1000);

    request.tuning.video_encoder = Some(VideoEncoder::H264Vaapi);
    convert_file_with_controls(request, &controls)
        .await
        .expect_err("the chosen encoder cannot run");
    assert_eq!(files_in(directory.path()), ["clip.mkv", "clip.mp4"]);
}
