//! 图片：预乘、缩放不糊不闪、圆角外面透明、SVG 按尺寸画。

use super::{Image, Svg, WrongPixelCount};
use crate::{Canvas, Rect};

fn pixel(canvas: &Canvas, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * canvas.width() + x) * 4) as usize;
    canvas.pixels()[index..index + 4]
        .try_into()
        .expect("四个字节")
}

#[test]
fn straight_alpha_is_premultiplied_once_and_sizes_are_checked() {
    let image = Image::from_rgba(1, 1, vec![200, 100, 0, 128]).expect("尺寸对");
    assert_eq!(&*image.pixels.data, &[100, 50, 0, 128]);
    assert_eq!(
        Image::from_rgba(2, 2, vec![0; 4]),
        Err(WrongPixelCount {
            expected: 16,
            got: 4
        })
    );
}

#[test]
fn shrinking_averages_instead_of_picking_pixels() {
    // 一像素一格的黑白棋盘：挑像素缩小会得到全黑或全白、移动时闪，按面积缩是均匀的灰。
    let size = 64;
    let data = (0..size * size)
        .flat_map(|index| {
            let white = (index % size + index / size) % 2 == 0;
            let value = if white { 255 } else { 0 };
            [value, value, value, 255]
        })
        .collect();
    let image = Image::from_premultiplied(size, size, data)
        .expect("尺寸对")
        .scaled(8, 8);
    for pixel in image.pixels.data.as_chunks::<4>().0 {
        assert!((110..=145).contains(&pixel[0]), "{pixel:?}");
        assert_eq!(pixel[3], 255);
    }
}

#[test]
fn a_rounded_frame_hides_the_corners_and_copies_the_middle() {
    let image = Image::from_rgba(40, 40, [30, 60, 90, 255].repeat(1600)).expect("尺寸对");
    let mut canvas = Canvas::new(60, 60);
    let bounds = canvas.bounds();
    let frame = Rect::new(10, 10, 40, 40);
    canvas
        .painter(bounds)
        .draw_image(&image, (10, 10), frame, 10.0);
    assert_eq!(pixel(&canvas, 30, 30), [30, 60, 90, 255], "中间原样拷");
    assert_eq!(pixel(&canvas, 10, 10), [0, 0, 0, 0], "角上透明");
    assert_eq!(pixel(&canvas, 5, 30), [0, 0, 0, 0], "框外不画");
}

#[test]
#[allow(clippy::disallowed_methods, reason = "测试自己写的 SVG")]
fn an_svg_renders_at_the_requested_size() {
    let svg = Svg::parse(br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#ff0000"/></svg>"##)
        .expect("合法的 SVG");
    assert_eq!(svg.size(), (10.0, 10.0));
    let image = svg.render(32, 32);
    assert_eq!((image.width(), image.height()), (32, 32));
    let center = &image.pixels.data[(16 * 32 + 16) * 4..][..4];
    assert_eq!(center, [255, 0, 0, 255]);
}

#[test]
#[allow(clippy::disallowed_methods, reason = "测试自己写的 SVG")]
fn images_decoded_on_another_thread_can_be_handed_back_whole() {
    let image = std::thread::spawn(|| Image::from_rgba(1, 1, vec![200, 100, 0, 128]))
        .join()
        .expect("后台线程跑完")
        .expect("尺寸对");
    assert_eq!(&*image.pixels.data, &[100, 50, 0, 128]);
    let icon = std::thread::spawn(|| {
        Svg::parse(br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>"#)
    })
    .join()
    .expect("后台线程跑完")
    .expect("自己写的 SVG");
    assert_eq!(icon.size(), (4.0, 4.0));
}
