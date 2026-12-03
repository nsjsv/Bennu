use std::path::PathBuf;
use std::time::Duration;

use iced::Size;

use super::*;
use crate::engine::test_support::test_engine;
use crate::engine::{PreviewEngine, PreviewLoadSurface};
use crate::preview::{DisplayMetrics, VideoPreviewPlayback};
use crate::video_preview::{
    FramePlan, VideoColor, VideoPrimaries, VideoStreamFacts, VideoTransfer, YuvMatrix,
};

fn facts() -> VideoStreamFacts {
    VideoStreamFacts {
        ordinal: 0,
        codec: "h264".to_owned(),
        width: 1920,
        height: 1080,
        sample_aspect: (1, 1),
        frame_rate: Some((30, 1)),
        rotation: 0,
        pixel_format: None,
        color: VideoColor {
            matrix: YuvMatrix::Bt709,
            transfer: VideoTransfer::Sdr,
            primaries: VideoPrimaries::Bt709,
        },
        interlaced: false,
        bit_rate: None,
    }
}

/// 侧边显示着一个视频；`measured` 时屏幕量好了（有出帧方式）。
fn showing(path: &Path, duration: Duration, measured: bool) -> PreviewEngine {
    let mut engine = test_engine(PreviewLoadSurface::RightDockedPanel);
    let mut playback = VideoPreviewPlayback::ready(path.to_path_buf(), Some(duration), false);
    if measured {
        playback.plan = Some(Arc::new(FramePlan::new(&facts(), Size::new(3840, 2160))));
    }
    engine.video_preview = Some(playback);
    engine
}

fn storyboard(engine: &PreviewEngine) -> Option<&crate::video_preview::VideoStoryboard> {
    engine.video_preview.as_ref()?.storyboard.as_ref()
}

fn cell() -> image::Handle {
    image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255])
}

#[test]
fn the_storyboard_starts_once_and_only_when_it_can() {
    let path = PathBuf::from("/videos/clip.mkv");

    // 屏幕还没量好：先不做，下次指上去再来。
    let mut unmeasured = showing(&path, Duration::from_secs(60), false);
    assert_eq!(unmeasured.start_video_storyboard().units(), 0);
    assert!(storyboard(&unmeasured).is_none());

    // 太短的不做。
    let mut short = showing(&path, Duration::from_secs(3), true);
    assert_eq!(short.start_video_storyboard().units(), 0);
    assert!(storyboard(&short).is_none());

    let mut engine = showing(&path, Duration::from_secs(60), true);
    engine.display = Some(DisplayMetrics {
        pixels: iced::Size::new(3840, 2160),
        scale_factor: 2.0,
    });
    assert!(engine.start_video_storyboard().units() > 0);
    let board = storyboard(&engine).expect("storyboard");
    // 长边 160 逻辑像素，比例跟画面一样。
    assert_eq!(board.pictures().cell_size, Size::new(160.0, 90.0));
    // 做过的不再做。
    assert_eq!(engine.start_video_storyboard().units(), 0);
}

#[test]
fn cells_land_on_their_own_video_and_go_away_with_it() {
    let path = PathBuf::from("/videos/clip.mkv");
    let mut engine = showing(&path, Duration::from_secs(60), true);
    drop(engine.start_video_storyboard());

    let picture = cell();
    drop(engine.accept_video_storyboard_cell(Path::new("/videos/other.mkv"), 3, cell()));
    assert!(storyboard(&engine)
        .expect("storyboard")
        .pictures()
        .picture_at(Duration::ZERO)
        .is_none());
    drop(engine.accept_video_storyboard_cell(&path, 3, picture.clone()));
    assert_eq!(
        storyboard(&engine)
            .expect("storyboard")
            .pictures()
            .picture_at(Duration::ZERO)
            .map(image::Handle::id),
        Some(picture.id())
    );

    // 换了文件：缩略图跟着旧的播放状态丢掉，新的要重新指上去才做。
    engine.video_preview = Some(VideoPreviewPlayback::ready(
        PathBuf::from("/videos/next.mkv"),
        Some(Duration::from_secs(60)),
        false,
    ));
    assert!(storyboard(&engine).is_none());
}
