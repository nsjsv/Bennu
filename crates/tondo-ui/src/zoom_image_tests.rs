//! 能放大的图（[`crate::zoom_image`]）：整张放进来正中；放大后按偏移摆、只画看得见的；换倍数滑过去，拖着时直接到。

use super::harness::Harness;
use crate::{zoom_image, App, Element, Image, WindowId};

/// 左边一格红、右边一格蓝，2:1。
fn halves() -> Image {
    Image::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).expect("两个像素")
}

struct Viewer {
    image: Image,
    scale: f32,
    offset: (f32, f32),
    instant: bool,
}

impl App for Viewer {
    fn view(&self, _window: WindowId) -> Element<Self> {
        zoom_image(Some(self.image.clone()), 2.0, 1.0)
            .zoom(self.scale, self.offset.0, self.offset.1)
            .instant(self.instant)
            .pixelated(true)
            .into()
    }
}

fn viewer() -> Harness<Viewer> {
    let mut harness = Harness::new(
        Viewer {
            image: halves(),
            scale: 1.0,
            offset: (0.0, 0.0),
            instant: false,
        },
        100,
        100,
    );
    harness.settle();
    harness
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn the_whole_image_fits_in_the_middle() {
    let harness = viewer();
    assert_eq!(harness.pixel(10, 50), RED);
    assert_eq!(harness.pixel(90, 50), BLUE);
    let outside = harness.pixel(50, 10);
    assert_ne!(outside, RED, "上下各空四分之一");
    assert_ne!(outside, BLUE);
}

#[test]
fn zooming_glides_and_panning_follows_at_once() {
    let mut harness = viewer();
    // 放大两倍、往右挪 50：红的那半盖满整块。
    harness.change(|app| {
        app.scale = 2.0;
        app.offset = (50.0, 0.0);
    });
    harness.frame();
    assert_ne!(harness.pixel(90, 50), RED, "头一帧还在路上");
    harness.settle();
    assert_eq!(harness.pixel(90, 50), RED);
    assert_eq!(harness.pixel(50, 5), RED, "上下也盖满了");
    // 拖着走：这一帧就到。
    harness.change(|app| {
        app.offset = (-50.0, 0.0);
        app.instant = true;
    });
    harness.frame();
    assert_eq!(harness.pixel(10, 50), BLUE);
}
