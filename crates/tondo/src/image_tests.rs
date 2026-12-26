//! 图片：预乘、缩放不糊不闪、圆角外面透明、SVG 按尺寸画。

use super::{Image, Svg, WrongPixelCount};
use crate::image_scale::{Resample, BAND_PIXELS};
use crate::{Canvas, Painter, Rect};

#[test]
fn straight_alpha_is_premultiplied_once_and_sizes_are_checked() {
    let image = Image::from_rgba(1, 1, vec![200, 100, 0, 128]).expect("尺寸对");
    // 存成画布的字节顺序：B、G、R、A。
    assert_eq!(image.premultiplied_pixels(), &[0, 50, 100, 128]);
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
    let image = Image::premultiplied(size, size, data).scaled(8, 8);
    for pixel in image.premultiplied_pixels().as_chunks::<4>().0 {
        assert!((110..=145).contains(&pixel[0]), "{pixel:?}");
        assert_eq!(pixel[3], 255);
    }
}

#[test]
fn scaling_keeps_colors_within_their_alpha_at_hard_edges() {
    // 白色不透明的块，旁边是透明：缩小、放大的滤波在边上会冲过头。
    let side = 40;
    let mut rgba = Vec::new();
    for _ in 0..side {
        for x in 0..side {
            let alpha = if x < side / 2 { 255 } else { 0 };
            rgba.extend_from_slice(&[255, 255, 255, alpha]);
        }
    }
    let image = Image::from_rgba(side, side, rgba).expect("尺寸对");
    for (width, height) in [(13, 13), (97, 97)] {
        let scaled = image.scaled(width, height);
        for pixel in scaled.premultiplied_pixels().as_chunks::<4>().0 {
            assert!(
                pixel[..3].iter().all(|channel| *channel <= pixel[3]),
                "{width}×{height}：预乘的颜色比透明度大 {pixel:?}"
            );
        }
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
    assert_eq!(canvas.rgba_at(30, 30), [30, 60, 90, 255], "中间原样拷");
    assert_eq!(canvas.rgba_at(10, 10), [0, 0, 0, 0], "角上透明");
    assert_eq!(canvas.rgba_at(5, 30), [0, 0, 0, 0], "框外不画");
}

#[test]
#[allow(clippy::disallowed_methods, reason = "测试自己写的 SVG")]
fn an_svg_renders_at_the_requested_size() {
    let svg = Svg::parse(br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#ff0000"/></svg>"##)
        .expect("合法的 SVG");
    assert_eq!(svg.size(), (10.0, 10.0));
    let image = svg.render(32, 32);
    assert_eq!((image.width(), image.height()), (32, 32));
    let center = &image.premultiplied_pixels()[(16 * 32 + 16) * 4..][..4];
    assert_eq!(center, [0, 0, 255, 255], "红色，画布的字节顺序");
}

#[test]
#[allow(clippy::disallowed_methods, reason = "测试自己写的 SVG")]
fn images_decoded_on_another_thread_can_be_handed_back_whole() {
    let image = std::thread::spawn(|| Image::from_rgba(1, 1, vec![200, 100, 0, 128]))
        .join()
        .expect("后台线程跑完")
        .expect("尺寸对");
    assert_eq!(image.premultiplied_pixels(), &[0, 50, 100, 128]);
    let icon = std::thread::spawn(|| {
        Svg::parse(br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>"#)
    })
    .join()
    .expect("后台线程跑完")
    .expect("自己写的 SVG");
    assert_eq!(icon.size(), (4.0, 4.0));
}

#[test]
fn a_region_is_scaled_alone_and_pixels_stay_blocks() {
    // 左边四格红、右边四格蓝：只取右边离红的远的三格放大，出来是蓝的（边上照常参考旁边的像素，拼在一起不露缝）。
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];
    let wide: Vec<u8> = [red; 4].into_iter().chain([blue; 4]).flatten().collect();
    let image = Image::from_rgba(8, 1, wide).expect("尺寸对");
    let right = image.region_scaled([5.0, 0.0, 3.0, 1.0], 6, 2, Resample::Smooth);
    // 画布的字节顺序是 B、G、R、A。
    assert!(right
        .premultiplied_pixels()
        .chunks(4)
        .all(|pixel| pixel[0] > 240 && pixel[2] < 16));
    // 按像素块放大：红蓝交界那两格各占一半，不插出紫色。
    let blocks = image.region_scaled([3.0, 0.0, 2.0, 1.0], 4, 1, Resample::Pixels);
    let row: Vec<&[u8]> = blocks.premultiplied_pixels().chunks(4).collect();
    assert_eq!(
        row,
        [
            &[0, 0, 255, 255][..],
            &[0, 0, 255, 255],
            &[255, 0, 0, 255],
            &[255, 0, 0, 255]
        ]
    );
    // 超出原图的那部分不算：只剩最右边那一格。
    let clipped = image.region_scaled([7.0, 0.0, 5.0, 1.0], 1, 1, Resample::Pixels);
    assert_eq!(clipped.premultiplied_pixels(), &[255, 0, 0, 255]);
}

/// 大图切成横条几个线程一起缩，条和条接起来的地方和整块缩的一样。
#[test]
fn bands_scaled_apart_join_without_a_seam() {
    let noise: Vec<u8> = (0..64 * 64u32)
        .flat_map(|at| {
            let [r, g, b, _] = at.wrapping_mul(2_654_435_761).to_le_bytes();
            [r, g, b, 255]
        })
        .collect();
    let image = Image::from_rgba(64, 64, noise).expect("64×64");
    let side = 1024;
    assert!(side * side > 2 * BAND_PIXELS, "切了好几条");
    let whole = image.scaled(side as u32, side as u32);
    let seam = BAND_PIXELS / side;
    let rows = seam - 4..seam + 4;
    let per_row = 64.0 / side as f64;
    let alone = image.region_scaled(
        [0.0, rows.start as f64 * per_row, 64.0, 8.0 * per_row],
        side as u32,
        8,
        Resample::Smooth,
    );
    let row = side * 4;
    let joined = &whole.premultiplied_pixels()[rows.start * row..rows.end * row];
    let apart = joined
        .iter()
        .zip(alone.premultiplied_pixels())
        .map(|(a, b)| a.abs_diff(*b))
        .max();
    assert!(apart <= Some(1), "差了 {apart:?}");
}

/// 每个像素都不一样的一张，`alpha` 一样浓。
fn noise(width: u32, height: u32, alpha: u8) -> Image {
    let rgba = (0..width * height).flat_map(|at| {
        let [r, g, b, _] = at.wrapping_mul(2_654_435_761).to_le_bytes();
        [r, g, b, alpha]
    });
    Image::from_rgba(width, height, rgba.collect()).expect("尺寸对")
}

/// 画的时候才缩的，和先缩好一张再画的一样；一块块重画的接起来和整块画的一点不差。
#[test]
fn a_region_scaled_while_painting_looks_like_one_scaled_ahead() {
    let slope = (0..160 * 120u32).flat_map(|at| {
        let (x, y) = ((at % 160) as u8, (at / 160) as u8);
        [x, 2 * y, 90, 255]
    });
    let slope = Image::from_rgba(160, 120, slope.collect()).expect("尺寸对");
    let grown = Rect::new(7, 5, 380, 290);
    let shrunk = Rect::new(7, 5, 61, 47);
    let region = [10.5, 4.0, 120.0, 100.25];
    for (photo, rect, tolerance) in [
        (&noise(160, 120, 255), grown, 3),
        (&noise(160, 120, 130), grown, 3),
        (&slope, shrunk, 2),
    ] {
        let frame = rect.inset(3);
        let paint = |pieces: &[Rect], draw: &dyn Fn(&mut Painter)| {
            let mut canvas = Canvas::new(400, 300);
            for piece in pieces {
                draw(&mut canvas.painter(*piece));
            }
            canvas
        };
        let everything = [Rect::new(0, 0, 400, 300)];
        let (width, height) = (rect.width as u32, rect.height as u32);
        let scaled = photo.region_scaled(region, width, height, Resample::Quick);
        let ahead = paint(&everything, &|painter| {
            painter.draw_image(&scaled, (rect.x, rect.y), frame, 12.0);
        });
        let late = |painter: &mut Painter| {
            painter.draw_image_region(photo, region, rect, frame, 12.0);
        };
        let whole = paint(&everything, &late);
        let apart = ahead.pixels().iter().zip(whole.pixels());
        let apart = apart.map(|(a, b)| a.abs_diff(*b)).max();
        assert!(apart <= Some(tolerance), "差了 {apart:?}");
        let pieces = [
            Rect::new(0, 0, 150, 300),
            Rect::new(150, 0, 250, 91),
            Rect::new(150, 91, 250, 209),
        ];
        assert!(whole.pixels() == paint(&pieces, &late).pixels());
    }
}

/// 要缩的图画到才缩：排了版没露出来的不花时间，缩好了不再拿着原图。
#[test]
fn a_scaled_picture_waits_until_it_is_painted() {
    let photo = noise(160, 120, 255);
    let source = photo.watch();
    let scaled = photo.scaled(40, 30);
    drop(photo);
    let mut canvas = Canvas::new(100, 100);
    let seen = Rect::new(0, 0, 100, 50);
    let at = |y| ((0, y), Rect::new(0, y, 40, 30));
    let (below, frame) = at(60);
    canvas.painter(seen).draw_image(&scaled, below, frame, 0.0);
    assert!(
        scaled.yet_to_scale().is_some() && source.is_alive(),
        "画在外面"
    );
    let (inside, frame) = at(10);
    canvas.painter(seen).draw_image(&scaled, inside, frame, 0.0);
    assert!(scaled.yet_to_scale().is_none() && !source.is_alive());
    assert_eq!(canvas.rgba_at(20, 20)[3], 255);
}
