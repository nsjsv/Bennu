use display_renderer::VideoCard;

use super::*;
use crate::video_preview::test_fixtures::video_fixture;
use crate::video_preview::{VideoColor, VideoPrimaries, VideoTransfer, YuvMatrix};

const SDR: VideoColor = VideoColor {
    matrix: YuvMatrix::Bt709,
    transfer: VideoTransfer::Sdr,
    primaries: VideoPrimaries::Bt709,
};

fn facts(width: u32, height: u32) -> VideoStreamFacts {
    VideoStreamFacts {
        ordinal: 0,
        codec: "h264".to_owned(),
        width,
        height,
        sample_aspect: (1, 1),
        frame_rate: Some((30, 1)),
        rotation: 0,
        pixel_format: None,
        color: SDR,
        interlaced: false,
        bit_rate: None,
    }
}

const FULL_HD_SCREEN: Size<u32> = Size::new(1920, 1080);

#[test]
fn picture_is_capped_at_the_screen_and_never_enlarged() {
    let uhd = FramePlan::new(&facts(3840, 2160), FULL_HD_SCREEN);
    assert_eq!((uhd.width(), uhd.height()), (1920, 1080));
    let small = FramePlan::new(&facts(640, 360), FULL_HD_SCREEN);
    assert_eq!((small.width(), small.height()), (640, 360));
    // 竖拍：先转正再按屏幕高度封顶。
    let portrait = FramePlan::new(
        &VideoStreamFacts {
            rotation: 90,
            ..facts(1920, 1080)
        },
        FULL_HD_SCREEN,
    );
    assert_eq!((portrait.width(), portrait.height()), (608, 1080));
    // DVD 的非方形像素拉成方形；奇数取偶。
    let dvd = FramePlan::new(
        &VideoStreamFacts {
            sample_aspect: (32, 27),
            ..facts(720, 480)
        },
        FULL_HD_SCREEN,
    );
    assert_eq!((dvd.width(), dvd.height()), (854, 480));
}

#[test]
fn frame_rate_is_capped_at_sixty() {
    let fast = FramePlan::new(
        &VideoStreamFacts {
            frame_rate: Some((120, 1)),
            ..facts(1280, 720)
        },
        FULL_HD_SCREEN,
    );
    assert_eq!(fast.frame_rate, (60, 1));
    let film = FramePlan::new(
        &VideoStreamFacts {
            frame_rate: Some((24000, 1001)),
            ..facts(1280, 720)
        },
        FULL_HD_SCREEN,
    );
    assert_eq!(film.frame_rate, (24000, 1001));
    let unknown = FramePlan::new(
        &VideoStreamFacts {
            frame_rate: None,
            ..facts(1280, 720)
        },
        FULL_HD_SCREEN,
    );
    assert_eq!(unknown.frame_rate, (30, 1));
}

#[test]
fn faster_playback_puts_out_fewer_frames_to_stay_at_sixty_on_screen() {
    let rate = |source, speed| {
        FramePlan::new(
            &VideoStreamFacts {
                frame_rate: Some(source),
                ..facts(1280, 720)
            },
            FULL_HD_SCREEN,
        )
        .at_speed(speed)
        .frame_rate
    };
    let [half, _, _, _, one_and_a_half, one_and_three_quarters, double, triple] =
        PlaybackSpeed::STEPS;
    assert_eq!(rate((60, 1), double), (30, 1));
    assert_eq!(rate((60, 1), one_and_a_half), (40, 1));
    assert_eq!(rate((60, 1), one_and_three_quarters), (240, 7));
    assert_eq!(rate((30, 1), triple), (20, 1));
    // 没超过的照视频自己的放。
    assert_eq!(rate((24000, 1001), double), (24000, 1001));
    assert_eq!(rate((60, 1), half), (60, 1));
    assert_eq!(rate((120, 1), half), (120, 1));
}

/// 隔行的每场一帧（25 帧的 50i 出 50 帧）；没超过每秒 60 张的不动它的时间；时间从片子开头数。
#[test]
fn filters_keep_source_times_and_thin_out_only_what_is_too_fast() {
    let interlaced = FramePlan::new(
        &VideoStreamFacts {
            interlaced: true,
            frame_rate: Some((25, 1)),
            ..facts(720, 576)
        },
        FULL_HD_SCREEN,
    );
    let times = "settb=AVTB,metadata=mode=add:key=bennu:value=1,\
                 metadata=mode=print:key=bennu:file='pipe\\:2':direct=1";
    let scale = "scale=720:576:out_range=tv:flags=bicubic+accurate_rnd";
    assert_eq!(
        interlaced.stream_filter(Duration::from_millis(1500), None, interlaced.scale_filter()),
        format!(
            "bwdif=deint=interlaced,setpts=PTS+1.500/TB,{scale},{times},format=nv12,\
             settb=1000,setpts=N"
        )
    );
    assert_eq!(interlaced.frame_length(), Duration::from_millis(20));
    let double = interlaced.at_speed(PlaybackSpeed::STEPS[6]);
    assert!(double
        .stream_filter(Duration::ZERO, None, double.scale_filter())
        .contains(",fps=30/1,scale="));
    assert_eq!(
        interlaced.still_filter(),
        format!("bwdif=deint=interlaced,{scale},format=nv12")
    );
}

#[test]
fn sources_deeper_than_eight_bits_stay_in_ten() {
    let hdr = FramePlan::new(
        &VideoStreamFacts {
            color: VideoColor {
                matrix: YuvMatrix::Bt2020,
                transfer: VideoTransfer::Pq { peak_nits: 1000 },
                primaries: VideoPrimaries::Bt2020,
            },
            ..facts(3840, 2160)
        },
        FULL_HD_SCREEN,
    );
    assert!(hdr.still_filter().ends_with("format=p010le"));
    assert_eq!(hdr.source.frame_bytes(), 1920 * 1080 * 3 / 2 * 2);
    let anime = FramePlan::new(
        &VideoStreamFacts {
            pixel_format: Some("yuv420p10le".to_owned()),
            ..facts(1920, 1080)
        },
        FULL_HD_SCREEN,
    );
    assert!(anime.still_filter().ends_with("format=p010le"));
}

#[tokio::test]
async fn ffmpeg_streams_whole_frames_and_seeks_to_stills() {
    let directory = tempfile::tempdir().expect("temp dir");
    let Some(path) = video_fixture(directory.path(), "clip.mkv", "320x240", 2, &[]) else {
        return;
    };
    let plan = FramePlan::new(&facts(320, 240), FULL_HD_SCREEN);

    let mut child = stream_command(&path, &plan, Duration::from_secs(1), None, None)
        .spawn()
        .expect("spawn ffmpeg");
    let mut stdout = child.stdout.take().expect("stdout");
    let mut frames = 0;
    while let Some(picture) = read_picture(&mut stdout, &plan).await.expect("read") {
        assert_eq!((picture.width(), picture.height()), (320, 240));
        frames += 1;
    }
    // 从第 1 秒起到 2 秒结束，30 帧每秒。
    assert!((29..=31).contains(&frames), "{frames}");

    for decode in [
        StillDecode::KeyframesOnly,
        StillDecode::FirstAfterSeek,
        StillDecode::Exact,
    ] {
        let mut child = still_command(&path, &plan, Duration::from_millis(1500), decode)
            .spawn()
            .expect("spawn ffmpeg");
        let mut stdout = child.stdout.take().expect("stdout");
        assert!(read_picture(&mut stdout, &plan)
            .await
            .expect("read")
            .is_some());
        assert!(read_picture(&mut stdout, &plan)
            .await
            .expect("read")
            .is_none());
    }
}

#[tokio::test]
async fn exact_still_is_the_same_frame_continuous_decoding_shows_there() {
    let directory = tempfile::tempdir().expect("temp dir");
    let Some(path) = video_fixture(directory.path(), "clip.mkv", "320x240", 2, &[]) else {
        return;
    };
    let plan = FramePlan::new(&facts(320, 240), FULL_HD_SCREEN);
    let target = Duration::from_millis(1500);

    let mut child = stream_command(&path, &plan, Duration::ZERO, None, None)
        .spawn()
        .expect("spawn ffmpeg");
    let mut stdout = child.stdout.take().expect("stdout");
    let mut continuous = None;
    // 30 帧每秒，1.5 秒是第 45 帧。
    for _ in 0..=45 {
        continuous = read_picture(&mut stdout, &plan).await.expect("read");
    }
    let continuous = continuous.expect("frame at 1.5 s");

    let mut child = still_command(&path, &plan, target, StillDecode::Exact)
        .spawn()
        .expect("spawn ffmpeg");
    let mut stdout = child.stdout.take().expect("stdout");
    let still = read_picture(&mut stdout, &plan)
        .await
        .expect("read")
        .expect("still");
    assert!(still.same_pixels(&continuous));
}

/// 几个线程写在输入前面才管解码；不写的话有几个核开几个，每个都压着几帧画面。
#[test]
fn a_single_frame_is_decoded_with_a_fixed_number_of_threads() {
    let plan = FramePlan::new(&facts(3840, 2160), FULL_HD_SCREEN);
    for decode in [
        StillDecode::KeyframesOnly,
        StillDecode::FirstAfterSeek,
        StillDecode::Exact,
    ] {
        let command = still_command(Path::new("/videos/clip.mkv"), &plan, Duration::ZERO, decode);
        let arguments: Vec<_> = command.as_std().get_args().collect();
        let place = |wanted: &str| arguments.iter().position(|argument| *argument == wanted);
        let threads = place("-threads").expect("states how many threads");
        assert_eq!(arguments[threads + 1], STILL_DECODER_THREADS);
        assert!(threads < place("-i").expect("input"));
    }
}

fn decoder_on_the_card(scales: bool) -> HardwareDecoder {
    HardwareDecoder {
        card: VideoCard::Vaapi {
            render_node: std::path::PathBuf::from("/dev/dri/renderD129"),
        },
        scales,
    }
}

#[test]
fn hardware_decoding_names_the_display_gpu_before_the_input() {
    let plan = FramePlan::new(&facts(1920, 1080), FULL_HD_SCREEN);
    let command = stream_command(
        Path::new("/videos/clip.mkv"),
        &plan,
        Duration::ZERO,
        Some(&decoder_on_the_card(true)),
        None,
    );
    let arguments = command
        .as_std()
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let input = arguments
        .iter()
        .position(|argument| argument == "-i")
        .expect("-i");
    let device = arguments
        .windows(2)
        .position(|pair| pair == ["-init_hw_device", "vaapi=hw:/dev/dri/renderD129"])
        .expect("named device");
    assert!(device < input);
    assert!(arguments
        .windows(4)
        .any(|four| four == ["-hwaccel", "vaapi", "-hwaccel_device", "hw"]));
}

/// 比屏幕大的在显卡上缩好再取回来；试过缩不对的卡、本来就不用缩的、要先在内存里转正或叠图片字幕的，照旧在 CPU 上缩。
#[test]
fn oversized_videos_are_scaled_on_a_card_that_does_it_right() {
    let card = decoder_on_the_card;
    let on_the_card = |facts: &VideoStreamFacts, card: &HardwareDecoder, subtitle| {
        let plan = FramePlan::new(facts, FULL_HD_SCREEN);
        let path = Path::new("/videos/clip.mkv");
        let command = stream_command(path, &plan, Duration::ZERO, Some(card), subtitle);
        let arguments = command
            .as_std()
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        let kept = arguments
            .iter()
            .any(|argument| argument == "-hwaccel_output_format");
        let scaled = arguments
            .iter()
            .any(|argument| argument.contains("hwupload,scale_vaapi=w=1920:h=1080:format=nv12:"));
        assert_eq!(kept, scaled);
        scaled
    };
    let uhd = facts(3840, 2160);
    assert!(on_the_card(&uhd, &card(true), None));
    assert!(!on_the_card(&uhd, &card(false), None));
    assert!(!on_the_card(&facts(1920, 1080), &card(true), None));
    let turned = VideoStreamFacts {
        rotation: 180,
        ..facts(3840, 2160)
    };
    assert!(!on_the_card(&turned, &card(true), None));
    let picture_subtitle = SubtitleBurn::Image { ordinal: 0 };
    assert!(!on_the_card(&uhd, &card(true), Some(&picture_subtitle)));
}
