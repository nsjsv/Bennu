//! 视频画面（[`crate::video`]）：按比例放进给的地方、两边留空，换一帧就重画。

use tondo::video::{ColorParams, SampleDepth};
use tondo::VideoFrame;

use super::harness::Harness;
use crate::{fill, video, App, Element, WindowId};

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

/// 一样亮的一帧（色度在中点，没有颜色）。
fn flat(width: u32, height: u32, luma: u8) -> VideoFrame {
    let mut bytes = vec![luma; (width * height) as usize];
    bytes.extend(std::iter::repeat_n(128, (width * height / 2) as usize));
    VideoFrame::new(width, height, SampleDepth::Eight, bt709(), bytes).expect("偶数边、字节数对")
}

struct Player {
    frame: VideoFrame,
}

impl App for Player {
    fn view(&self, _window: WindowId) -> Element<Self> {
        video(self.frame.clone())
            .width(fill())
            .height(fill())
            .into()
    }
}

#[test]
fn a_frame_is_fitted_into_its_box_and_a_new_frame_repaints() {
    // 方的一帧放进 200×100：放大到 100×100，左右各空 50。
    let mut harness = Harness::new(
        Player {
            frame: flat(20, 20, 235),
        },
        200,
        100,
    );
    harness.settle();
    let white = [255, 255, 255, 255];
    assert_eq!(harness.pixel(100, 50), white, "有限范围的 235 是白");
    assert_eq!(harness.pixel(52, 2), white);
    assert_ne!(harness.pixel(20, 50), white, "两边留空");
    assert_ne!(harness.pixel(180, 50), white);

    harness.change(|player| player.frame = flat(20, 20, 16));
    harness.settle();
    assert_eq!(harness.pixel(100, 50), [0, 0, 0, 255], "换成黑的一帧就重画");
}
