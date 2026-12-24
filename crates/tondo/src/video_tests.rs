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
    assert!(
        (compressed_nits(10.0, 1000.0) - 10.0).abs() < 0.05,
        "暗部原样"
    );
    assert!(
        compressed_nits(1000.0, 1000.0) <= SDR_WHITE_NITS * 1.001,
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

/// 一帧在 CPU 上从 YUV 到能贴上画布要多久：普通视频、10 位高动态，几种大小。
/// `cargo test --profile fast -p tondo video_costs -- --ignored --nocapture`。
#[test]
#[ignore = "量快慢时手动跑"]
fn video_costs() {
    let cases = [
        ("1080p → 1280×720", (1920, 1080), (1280, 720)),
        ("1080p → 1920×1080", (1920, 1080), (1920, 1080)),
        ("1080p → 2560×1440", (1920, 1080), (2560, 1440)),
        ("4K → 1440p", (3840, 2160), (2560, 1440)),
    ];
    for (depth, transfer) in [(SampleDepth::Eight, 0.0), (SampleDepth::Sixteen, 1.0)] {
        for (name, (width, height), (shown_width, shown_height)) in cases {
            let mut color = bt709();
            color.modes = [depth.code_divisor(), transfer, transfer, 0.0];
            let frames: Vec<VideoFrame> = (0..12_usize)
                .map(|index| {
                    let length = frame_bytes(width, height, depth);
                    let bytes = (0..length)
                        .map(|at| ((at / 7 + index * 31) % 200 + 20) as u8)
                        .collect();
                    VideoFrame::new(width, height, depth, color, bytes).expect("偶数边")
                })
                .collect();
            // 和放的时候一样：画完一帧就扔，下一帧接着用那块内存。
            let mut took: Vec<std::time::Duration> = frames
                .into_iter()
                .map(|frame| {
                    let started = std::time::Instant::now();
                    std::hint::black_box(frame.scaled(shown_width, shown_height));
                    started.elapsed()
                })
                .collect();
            took.sort();
            println!("{depth:?} {name}：中位 {:?}，最慢 {:?}", took[6], took[11]);
        }
    }
}

/// 同一路视频的下一帧照上一帧画的大小在后台先转好，画的时候直接用；显卡在画时不白转。
#[test]
fn the_next_frame_of_a_video_is_prepared_at_the_size_last_drawn() {
    let source = VideoSource::new(4, 2, SampleDepth::Eight, bt709()).expect("偶数边");
    let frame = || source.frame(Box::from([128; 12])).expect("字节数对");
    let prepared = |frame: &VideoFrame| {
        frame.prepare();
        let image = frame.inner.scaled.lock().expect("没崩");
        image.as_ref().map(|image| (image.width(), image.height()))
    };
    assert_eq!(prepared(&frame()), None);
    frame().scaled(8, 6);
    assert_eq!(prepared(&frame()), Some((8, 6)));
    frame().drawn_by_gpu();
    assert_eq!(prepared(&frame()), None);
}

/// 放着视频时不再向系统要内存：上一帧没了，它的缓冲给下一帧用；窗口改了大小就按新的要，内容照样对。
#[test]
fn a_finished_frame_hands_its_buffers_to_the_next() {
    let source = VideoSource::new(4, 2, SampleDepth::Eight, bt709()).expect("偶数边");
    let play = |luma: u8, side: u32| {
        let mut bytes = source.buffer();
        bytes.fill(128);
        bytes[..8].fill(luma);
        let buffers = bytes.as_ptr();
        let frame = source.frame(bytes).expect("字节数对");
        let image = frame.scaled(side, side);
        let pixels = image.premultiplied_pixels();
        assert!(pixels
            .iter()
            .all(|value| *value == pixels[0] || *value == 255));
        (buffers, pixels.as_ptr(), pixels[0], pixels.len())
    };
    let first = play(16, 8);
    let second = play(235, 8);
    assert_eq!((first.0, first.1), (second.0, second.1));
    assert_eq!((first.2, second.2), (0, 255));
    assert_eq!(play(16, 16).3, 16 * 16 * 4);
}

/// 同一帧按两种大小画（切全屏时新旧两份画面叠着换）、几个线程分条画，后台还在提前转。转颜色也要这几个线程帮忙：画的时候等着
/// 颜色转好的话，就谁也走不动，整个窗口卡死。
#[test]
fn painting_a_frame_on_several_threads_never_waits_for_itself() {
    let (finished, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (width, height) = (1280, 720);
        let source = VideoSource::new(width, height, SampleDepth::Eight, bt709()).expect("偶数边");
        let mut canvas = Canvas::new(width * 2, height * 2);
        let whole = canvas.bounds();
        let smaller = Rect::new(100, 100, whole.width - 200, whole.height - 200);
        for shade in 0..10 {
            let bytes = vec![shade * 20; frame_bytes(width, height, SampleDepth::Eight)];
            let frame = source.frame(bytes.into()).expect("字节数对");
            let ahead = frame.clone();
            let preparing = std::thread::spawn(move || ahead.prepare());
            let mut painter = canvas.painter(whole);
            painter.draw_video(&frame, whole);
            painter.draw_video(&frame, smaller);
            drop(painter);
            preparing.join().expect("提前转不会崩");
        }
        finished.send(()).expect("还在等");
    });
    done.recv_timeout(Duration::from_secs(20))
        .expect("画着画着互相等住了");
}
