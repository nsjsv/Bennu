use crate::core::image::{Handle, Image};
use crate::core::renderer::Renderer as _;
use crate::core::{Color, Font, Pixels, Rectangle, Size};
use crate::graphics::Viewport;
use crate::{ClipMask, Renderer};

const WINDOW: Size = Size::new(80.0, 10.0);
const BACKGROUND: Color = Color::WHITE;

/// 一张 4×1 的纯红小图放大 10 倍画在 `bounds` 里，返回第一行每个像素是不是红的。
fn red_columns(bounds: Rectangle) -> Vec<bool> {
    let physical = Size::new(WINDOW.width as u32, WINDOW.height as u32);
    let mut renderer = Renderer::new(Font::DEFAULT, Pixels(16.0));
    renderer.reset(Rectangle::with_size(WINDOW));
    let handle = Handle::from_rgba(4, 1, [255, 0, 0, 255].repeat(4));
    crate::core::image::Renderer::draw_image(
        &mut renderer,
        Image::new(handle),
        bounds,
        Rectangle::with_size(WINDOW),
    );
    let mut pixels = vec![0_u32; (physical.width * physical.height) as usize];
    let mut clip = ClipMask::new(physical.width, physical.height).unwrap();
    renderer.draw(
        &mut tiny_skia::PixmapMut::from_bytes(
            bytemuck::cast_slice_mut(&mut pixels),
            physical.width,
            physical.height,
        )
        .unwrap(),
        &mut clip,
        &Viewport::with_physical_size(physical, 1.0),
        &[Rectangle::with_size(WINDOW)],
        BACKGROUND,
    );
    pixels[..physical.width as usize]
        .iter()
        // 画布按窗口表面的格式存，蓝绿红透明。
        .map(|pixel| pixel.to_ne_bytes() == [0, 0, 255, 255])
        .collect()
}

#[test]
fn a_magnified_image_is_drawn_exactly_where_it_is_laid_out() {
    // 19 不是 10（一个原图像素放大后的宽）的整数倍：按原图像素取整的话会从 10 开始画。
    let red = red_columns(Rectangle::new((19.0, 0.0).into(), Size::new(40.0, 10.0)));
    assert!(!red[..19].iter().any(|&red| red), "{red:?}");
    assert!(red[19..59].iter().all(|&red| red), "{red:?}");
    assert!(!red[59..].iter().any(|&red| red), "{red:?}");
}
