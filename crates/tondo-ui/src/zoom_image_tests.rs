//! 能放大的图（[`crate::zoom_image`]）：整张放进来正中；放大后按偏移摆、只画看得见的；换倍数滑过去，拖着时直接到。

use super::harness::Harness;
use crate::{zoom_image, App, Element, Image, WindowId};

/// 左红右蓝；够大，缩放时只有交界那一两个像素是混的。
fn halves() -> Image {
    let row = [[255, 0, 0, 255], [0, 0, 255, 255]].map(|color| color.repeat(100));
    Image::from_rgba(200, 100, row.concat().repeat(100)).expect("大小对得上")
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

struct Detailed;

impl App for Detailed {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let blue = Image::from_rgba(1, 1, vec![0, 0, 255, 255]).expect("一个像素");
        // 整张是红蓝两半，左上那八分之一盖一块蓝的。
        zoom_image(Some(halves()), 2.0, 1.0)
            .piece(blue, [0.0, 0.0, 0.25, 0.5])
            .into()
    }
}

#[test]
fn a_piece_covers_its_part_of_the_picture() {
    let mut harness = Harness::new(Detailed, 100, 100);
    harness.settle();
    // 图摆在 0..100 × 25..75：那块是 0..25 × 25..50。
    assert_eq!(harness.pixel(10, 30), BLUE);
    assert_eq!(harness.pixel(10, 60), RED, "那块以外照旧");
    assert_eq!(harness.pixel(40, 30), RED);
}

/// 一张照片，放大了拖着看。
struct Photo {
    image: Image,
    offset: (f32, f32),
    /// 盖在上面的细节，一块块到。
    details: Vec<(Image, [f32; 4])>,
}

impl App for Photo {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let photo = zoom_image(Some(self.image.clone()), 40.0, 30.0)
            .zoom(8.0, self.offset.0, self.offset.1)
            .instant(true);
        let details = self.details.iter().cloned();
        details
            .fold(photo, |photo, (detail, area)| photo.piece(detail, area))
            .into()
    }
}

fn photo(offset: (f32, f32)) -> Harness<Photo> {
    let pixels = (0..40 * 30u32).flat_map(|at| {
        let (x, y) = (at % 40, at / 40);
        [(x * 6) as u8, (y * 8) as u8, ((x * y) % 256) as u8, 255]
    });
    let image = Image::from_rgba(40, 30, pixels.collect()).expect("40×30");
    let mut harness = Harness::new(
        Photo {
            image,
            offset,
            details: Vec::new(),
        },
        120,
        90,
    );
    harness.settle();
    harness
}

fn assert_same(got: &Harness<Photo>, want: &Harness<Photo>, when: &str) {
    for (x, y) in (0..90).flat_map(|y| (0..120).map(move |x| (x, y))) {
        let (got, want) = (got.pixel(x, y), want.pixel(x, y));
        let apart = got.iter().zip(want).map(|(a, b)| a.abs_diff(b)).max();
        assert!(
            apart <= Some(1),
            "{when} 的 ({x}, {y})：{got:?}，该是 {want:?}"
        );
    }
}

/// 拖着走只补新露出来的那几条，拼出来的和一开始就停在那儿的一样，看不出缝。
#[test]
fn dragging_leaves_no_seams() {
    let path = [
        (30.0, 0.0),
        (75.0, -20.0),
        (190.0, -140.0),
        (60.0, -200.0),
        (-250.0, 90.0),
        (-255.0, 95.0),
        (400.0, 300.0),
    ];
    let mut dragged = photo((0.0, 0.0));
    for offset in path {
        dragged.change(|app| app.offset = offset);
        dragged.frame();
        let fresh = photo(offset);
        assert_same(&dragged, &fresh, &format!("{offset:?}"));
    }
}

/// 细节一块块到、中间还拖着走，画出来的和一次给齐的一样。
#[test]
fn details_arriving_one_by_one_look_like_all_at_once() {
    let solid = |blue: u8| Image::from_rgba(1, 1, vec![0, 255, blue, 255]).expect("一个像素");
    let details = [
        (solid(0), [0.4, 0.4, 0.5, 0.5]),
        (solid(255), [0.45, 0.45, 0.6, 0.6]),
        (solid(128), [0.5, 0.3, 0.6, 0.45]),
    ];
    let mut gradual = photo((0.0, 0.0));
    // 后到的不一定在最上面。
    for order in [vec![1], vec![1, 2], vec![0, 1, 2]] {
        gradual.change(|app| {
            app.details = order.iter().map(|at| details[*at].clone()).collect();
            app.offset.0 += 20.0;
        });
        gradual.frame();
    }
    let mut at_once = photo((60.0, 0.0));
    at_once.change(|app| app.details = details.to_vec());
    at_once.settle();
    assert_same(&gradual, &at_once, "给齐以后");
}
