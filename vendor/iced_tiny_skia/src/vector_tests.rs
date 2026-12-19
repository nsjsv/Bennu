use crate::core::renderer::Renderer as _;
use crate::core::svg::{Handle, Svg};
use crate::core::{Color, Font, Pixels, Radians, Rectangle, Size};
use crate::graphics::Viewport;
use crate::{ClipMask, Renderer};

const WINDOW: Size = Size::new(80.0, 20.0);

/// 左半边红、右半边透明的 20×20 图标，转 `radians` 后画在 x = 40 处，返回中间那一行每个像素是不是红的。
fn red_columns(radians: f32) -> Vec<bool> {
    let physical = Size::new(WINDOW.width as u32, WINDOW.height as u32);
    let mut renderer = Renderer::new(Font::DEFAULT, Pixels(16.0));
    renderer.reset(Rectangle::with_size(WINDOW));
    let handle = Handle::from_memory(
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect width="10" height="20" fill="red"/></svg>"#
            .as_slice(),
    );
    crate::core::svg::Renderer::draw_svg(
        &mut renderer,
        Svg::new(handle).rotation(Radians(radians)),
        Rectangle::new((40.0, 0.0).into(), Size::new(20.0, 20.0)),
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
        Color::WHITE,
    );
    let row = 10 * physical.width as usize;
    pixels[row..row + physical.width as usize]
        .iter()
        // 画布按窗口表面的格式存，蓝绿红透明；转着画的边上有抗锯齿，只认几乎纯红的。
        .map(|pixel| {
            let [blue, green, red, _] = pixel.to_ne_bytes();
            red > 240 && green < 16 && blue < 16
        })
        .collect()
}

/// 转着的图标照转了画在原地，不缩、不挪：转半圈红的那半到了右边。
#[test]
fn a_rotated_icon_is_drawn_turned_where_it_is_laid_out() {
    let upright = red_columns(0.0);
    assert!(upright[41..49].iter().all(|&red| red), "{upright:?}");
    assert!(!upright[51..].iter().any(|&red| red), "{upright:?}");

    let turned = red_columns(std::f32::consts::PI);
    assert!(!turned[..49].iter().any(|&red| red), "{turned:?}");
    assert!(turned[51..59].iter().all(|&red| red), "{turned:?}");
    assert!(!turned[61..].iter().any(|&red| red), "{turned:?}");
}
