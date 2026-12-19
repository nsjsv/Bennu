//! 视频画面在 CPU 上的那一路：YUV 换成屏幕颜色的公式、交进来的帧对不对得上、画到画布上等比放进给的地方。

use super::*;
use crate::{Canvas, Rect};

/// BT.709 有限范围的普通视频。
fn bt709() -> ColorParams {
    let (kr, kb) = (0.2126_f32, 0.0722_f32);
    let kg = 1.0 - kr - kb;
    ColorParams {
        rows: [
            [1.0, 0.0, 2.0 * (1.0 - kr), 0.0],
            [
                1.0,
                -2.0 * kb * (1.0 - kb) / kg,
                -2.0 * kr * (1.0 - kr) / kg,
                0.0,
            ],
            [1.0, 2.0 * (1.0 - kb), 0.0, 0.0],
        ],
        modes: [SampleDepth::Eight.code_divisor(), 0.0, 0.0, 0.0],
    }
}

/// `width × height` 一样颜色的 nv12 帧。
fn flat(width: u32, height: u32, (y, cb, cr): (u8, u8, u8)) -> VideoFrame {
    let mut bytes = vec![y; (width * height) as usize];
    for _ in 0..(width * height / 4) {
        bytes.extend([cb, cr]);
    }
    VideoFrame::new(width, height, SampleDepth::Eight, bt709(), bytes).expect("偶数边、字节数对")
}

#[test]
fn limited_range_white_and_black_land_on_the_ends() {
    let params = bt709();
    let white = params.display_rgb(235.0, 128.0, 128.0);
    let black = params.display_rgb(16.0, 128.0, 128.0);
    for channel in white {
        assert!((channel - 1.0).abs() < 1e-4, "白：{white:?}");
    }
    for channel in black {
        assert!(channel.abs() < 1e-4, "黑：{black:?}");
    }
}

#[test]
fn the_pq_curve_round_trips_and_highlights_are_capped_at_display_white() {
    for nits in [0.1_f32, 100.0, 203.0, 1000.0, 4000.0] {
        let back = pq_to_nits(nits_to_pq(nits));
        assert!((back - nits).abs() / nits < 1e-3, "{nits} → {back}");
    }
    assert!((compressed_nits(10.0) - 10.0).abs() < 0.05, "暗部原样");
    assert!(
        compressed_nits(HDR_SOURCE_PEAK_NITS) <= SDR_WHITE_NITS * 1.001,
        "峰值压到白以内"
    );
}

#[test]
fn a_frame_must_have_even_sides_and_the_bytes_it_says() {
    assert_eq!(
        VideoFrame::new(3, 2, SampleDepth::Eight, bt709(), vec![0; 9]).err(),
        Some(VideoFrameError::OddSize {
            width: 3,
            height: 2
        })
    );
    assert_eq!(
        VideoFrame::new(4, 2, SampleDepth::Sixteen, bt709(), vec![0; 12]).err(),
        Some(VideoFrameError::WrongByteCount {
            expected: 24,
            got: 12
        })
    );
}

#[test]
fn a_frame_fits_its_area_at_its_own_aspect_ratio_and_leaves_the_rest_alone() {
    let video = flat(4, 2, (235, 128, 128));
    let mut canvas = Canvas::new(40, 40);
    let area = Rect::new(0, 0, 40, 40);
    canvas.painter(area).draw_video(&video, area);
    let white = |x: u32, y: u32| canvas.rgba_at(x, y) == [255, 255, 255, 255];
    // 2:1 的帧按宽放满：40×20，竖着在正中（10..30）。
    assert!(white(0, 10) && white(39, 29), "帧放满了宽");
    assert!(!white(20, 9) && !white(20, 30), "上下没画");
    let first = video.identity();
    assert_ne!(
        flat(4, 2, (16, 128, 128)).identity(),
        first,
        "每帧身份不一样"
    );
    assert_eq!(video.clone().identity(), first, "克隆的是同一帧");
}
