//! 整块淡一些（[`crate::faded`]）和不跟颜色角色的字（[`crate::Text::color`]）：画出来的像素。

use tondo::Color;

use super::harness::Harness;
use crate::{container, faded, text, App, Element, TextSize, Tone, WindowId};

const WIDTH: u32 = 200;
const HEIGHT: u32 = 120;

/// 左上角一块实心的强调色，`opacity` 不是 1 时整块淡下去。
struct Block {
    opacity: Option<f32>,
}

impl App for Block {
    fn view(&self, _window: WindowId) -> Element<Self> {
        let block: Element<Self> = container(text(""))
            .width(60.0)
            .height(40.0)
            .background(Tone::Accent)
            .into();
        match self.opacity {
            Some(opacity) => faded(block, opacity).into(),
            None => block,
        }
    }
}

fn block_pixel(opacity: Option<f32>) -> [u8; 4] {
    let mut harness = Harness::new(Block { opacity }, WIDTH, HEIGHT);
    harness.settle();
    harness.pixel(20, 20)
}

/// 淡了的那块介于原样和窗口底之间，1 是原样。
#[test]
fn a_faded_block_sits_between_itself_and_the_window_behind() {
    let solid = block_pixel(None);
    let whole = block_pixel(Some(1.0));
    let half = block_pixel(Some(0.5));
    let background = {
        let mut harness = Harness::new(Block { opacity: Some(0.0) }, WIDTH, HEIGHT);
        harness.settle();
        harness.pixel(20, 20)
    };
    assert_eq!(whole, solid);
    assert_ne!(solid, background, "the block shows at all");
    for channel in 0..3 {
        let (low, high) = match solid[channel] < background[channel] {
            true => (solid[channel], background[channel]),
            false => (background[channel], solid[channel]),
        };
        assert!(
            (low..=high).contains(&half[channel]),
            "channel {channel}: {half:?} not between {solid:?} and {background:?}"
        );
    }
    assert_ne!(half, solid);
    assert_ne!(half, background);
}

/// 换了浓淡一点点变过去；变得屏幕上看不出时不重画。
#[test]
fn a_change_of_opacity_is_gradual_and_one_too_small_to_show_repaints_nothing() {
    let mut harness = Harness::new(Block { opacity: Some(1.0) }, WIDTH, HEIGHT);
    harness.settle();
    let solid = harness.pixel(20, 20);
    harness.change(|app| app.opacity = Some(0.5));
    harness.frame();
    harness.frame();
    let on_the_way = harness.pixel(20, 20);
    harness.settle();
    let half = harness.pixel(20, 20);
    assert_eq!(half, block_pixel(Some(0.5)));
    assert!(on_the_way != solid && on_the_way != half);

    harness.change(|app| app.opacity = Some(0.5005));
    while harness.wants_frame() {
        assert_eq!(harness.frame().rects().len(), 0);
    }
}

struct Red;

impl App for Red {
    fn view(&self, _window: WindowId) -> Element<Self> {
        text("■■■■")
            .size(TextSize::Headline)
            .color(Color::rgba(1.0, 0.0, 0.0, 1.0))
            .into()
    }
}

/// 设了颜色的字照那个颜色画，不照颜色角色。
#[test]
fn text_with_its_own_color_paints_in_that_color() {
    let mut harness = Harness::new(Red, WIDTH, HEIGHT);
    harness.settle();
    let red = (0..HEIGHT as i32)
        .flat_map(|y| (0..WIDTH as i32).map(move |x| (x, y)))
        .map(|(x, y)| harness.pixel(x, y))
        .any(|[r, g, b, _]| r > 200 && g < 60 && b < 60);
    assert!(red, "no red pixel in the text");
}
