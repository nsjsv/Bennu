//! 分给几个线程一条条画的，和一个线程整块画的一模一样。

use super::band_count;
use crate::raster::scale_channels;
use crate::{Canvas, Color, FontStyle, FontWeight, Frost, Image, Painter, Rect, TextSystem};

/// 一整窗那么大：切成几条，画不完时几个线程一起画。
const SIZE: (u32, u32) = (2560, 1440);

/// 什么都有一点：整窗的底、各种圆角、大小阴影（角能查表的和不能的）、描边、线、圆、弧、图标、
/// 带圆角的图、字。不少东西跨在两条的分界上。
fn scene(painter: &mut Painter, text: &mut TextSystem, image: &Image) {
    let bounds = Rect::new(0, 0, SIZE.0 as i32, SIZE.1 as i32);
    painter.clear(bounds, Color::hex(0x202428));
    painter.draw_shadow(
        Rect::new(40, 30, 560, 360),
        8,
        28.0,
        24.0,
        Color::rgba(0.0, 0.0, 0.0, 0.4),
    );
    painter.fill_rounded_rect(Rect::new(40, 30, 560, 360), 28.0, Color::hex(0xf4f1ea));
    painter.draw_shadow(
        Rect::new(300, 50, 120, 70),
        4,
        16.0,
        14.0,
        Color::rgba(0.1, 0.0, 0.2, 0.5),
    );
    painter.fill_rounded_rect(Rect::new(300, 50, 120, 70), 16.0, Color::hex(0x6b5bd6));
    painter.fill_rounded_rect_scaled(
        Rect::new(70, 60, 180, 90),
        20.0,
        (0.93, 0.97),
        Color::hex(0x2a9d8f).with_alpha(0.7),
    );
    painter.fill_rounded_edges(
        [80.3, 170.6, 260.2, 225.4],
        12.0,
        Color::hex(0xe76f51).with_alpha(0.8),
    );
    painter.stroke_rounded_rect(
        Rect::new(450, 150, 120, 80),
        14.0,
        2.5,
        Color::hex(0x264653),
    );
    painter.stroke_rounded_rect_scaled(
        Rect::new(450, 250, 120, 80),
        14.0,
        0.95,
        1.5,
        Color::hex(0x264653),
    );
    painter.draw_polyline(
        &[(60.0, 260.0), (120.0, 330.0), (240.0, 240.0)],
        3.0,
        Color::hex(0x1d3557),
    );
    painter.fill_circle((330.0, 200.0), 40.0, Color::hex(0xffb703).with_alpha(0.9));
    painter.stroke_circle((330.0, 300.0), 30.0, 4.0, Color::hex(0x219ebc));
    painter.stroke_arc((400.0, 300.0), 26.0, 5.0, (0.3, 4.0), Color::hex(0xfb8500));
    painter.draw_cached(
        9,
        Rect::new(500, 60, 48, 48),
        Color::hex(0x8338ec),
        |inner, local| {
            inner.fill_circle((24.0, 24.0), 18.0, Color::hex(0xffffff));
            inner.fill_rect(
                Rect::new(local.x + 4, local.y + 22, 40, 4),
                Color::hex(0xffffff),
            );
        },
    );
    // 转着的图标，跨在小块的分界上。
    painter.draw_cached_turned(
        10,
        Rect::new(480, 120, 48, 48),
        0.6,
        Color::hex(0x8338ec),
        |inner, _| inner.fill_rect(Rect::new(4, 22, 40, 4), Color::hex(0xffffff)),
    );
    painter.draw_image(image, (90, 300), Rect::new(90, 300, 90, 64), 12.0);
    let line = text.line("一行字 Tondo 分条画 0123", 30.0, FontWeight::Semibold);
    line.draw(painter, text, 60, 120, Color::hex(0x111111));
    // 淡下去的一组，跨好几条；组里还套着一组。
    painter.faded(Rect::new(380, 240, 240, 150), 0.45, |inner| {
        inner.fill_rounded_rect(Rect::new(390, 250, 220, 130), 18.0, Color::hex(0x3a86ff));
        line.draw(inner, text, 400, 300, Color::hex(0xffffff));
        inner.faded(Rect::new(500, 260, 100, 100), 0.6, |deeper| {
            deeper.fill_circle((550.0, 310.0), 40.0, Color::hex(0xff006e));
        });
    });
    let mut clipped = painter.clipped(Rect::new(200, 0, 120, SIZE.1 as i32));
    clipped.fill_rect(
        Rect::new(0, 150, SIZE.0 as i32, 40),
        Color::rgba(1.0, 1.0, 1.0, 0.35),
    );
}

#[test]
fn painting_in_bands_matches_painting_on_one_thread() {
    let bounds = Rect::new(0, 0, SIZE.0 as i32, SIZE.1 as i32);
    assert!(band_count(bounds.area()) > 1, "整块要大到切成几条画");
    let mut text = TextSystem::new();
    let image = Image::from_rgba(
        120,
        80,
        (0..120 * 80)
            .flat_map(|index| [(index % 251) as u8, (index / 97) as u8, 160, 255])
            .collect(),
    )
    .expect("尺寸对");
    let mut whole = Canvas::new(SIZE.0, SIZE.1);
    scene(&mut whole.painter(bounds), &mut text, &image);
    // 一小块一小块画：每块都小到在调用的线程上直接画。
    let mut tiled = Canvas::new(SIZE.0, SIZE.1);
    let tile: i32 = 250;
    assert_eq!(band_count(i64::from(tile * tile)), 1);
    for y in (0..SIZE.1 as i32).step_by(tile as usize) {
        for x in (0..SIZE.0 as i32).step_by(tile as usize) {
            let region = Rect::new(x, y, tile, tile);
            scene(&mut tiled.painter(region), &mut text, &image);
        }
    }
    let width = SIZE.0 as usize;
    for (index, (got, wanted)) in whole
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(tiled.pixels().as_chunks::<4>().0)
        .enumerate()
    {
        assert_eq!(got, wanted, "({}, {})", index % width, index / width);
    }
}

/// 背后模糊要读前面画好的：整块一起画时，它前面的都画完了才模糊，模糊完后面的才画上去，
/// 和分三次画（前面的、模糊、后面的）一样。
#[test]
fn a_blur_waits_for_everything_painted_before_it() {
    let glass = Rect::new(150, 100, 340, 200);
    let before = |painter: &mut Painter| {
        painter.fill_rect(Rect::new(0, 0, 320, SIZE.1 as i32), Color::hex(0x000000));
        painter.fill_rect(Rect::new(320, 0, 320, SIZE.1 as i32), Color::hex(0xffffff));
        painter.fill_circle((320.0, 200.0), 90.0, Color::hex(0xff3300));
    };
    let after = |painter: &mut Painter| {
        painter.stroke_rounded_rect(glass, 18.0, 1.0, Color::hex(0x00ff00));
    };
    let bounds = Rect::new(0, 0, SIZE.0 as i32, SIZE.1 as i32);
    let mut together = Canvas::new(SIZE.0, SIZE.1);
    {
        let mut painter = together.painter(bounds);
        before(&mut painter);
        painter.blur_behind(glass, 18.0, Frost::new(14.0));
        after(&mut painter);
    }
    let mut apart = Canvas::new(SIZE.0, SIZE.1);
    before(&mut apart.painter(bounds));
    apart
        .painter(bounds)
        .blur_behind(glass, 18.0, Frost::new(14.0));
    after(&mut apart.painter(bounds));
    assert!(together.pixels() == apart.pixels());
    let middle = together.rgba_at(230, 200);
    assert!(
        middle[0] > 20 && middle[0] < 250,
        "模糊过的边界是混出来的颜色：{middle:?}"
    );
}

/// 淡下去的一组整块混上去：组里后画的盖住先画的，叠着的地方透出来的只有底，没有组里先画的那个。
#[test]
fn a_faded_group_blends_as_one_layer() {
    let area = Rect::new(0, 0, 40, 20);
    let mut grouped = Canvas::new(40, 20);
    {
        let mut painter = grouped.painter(area);
        painter.fill_rect(area, Color::hex(0xffffff));
        painter.faded(area, 0.5, |inner| {
            inner.fill_rect(Rect::new(0, 0, 30, 20), Color::hex(0xff0000));
            inner.fill_rect(Rect::new(10, 0, 30, 20), Color::hex(0x0000ff));
        });
    }
    let mut direct = Canvas::new(40, 20);
    {
        let mut painter = direct.painter(area);
        painter.fill_rect(area, Color::hex(0xffffff));
        painter.fill_rect(Rect::new(0, 0, 10, 20), Color::rgba(1.0, 0.0, 0.0, 0.5));
        painter.fill_rect(Rect::new(10, 0, 30, 20), Color::rgba(0.0, 0.0, 1.0, 0.5));
    }
    for (got, wanted) in grouped.pixels().iter().zip(direct.pixels()) {
        assert!(got.abs_diff(*wanted) <= 1, "{got} 对 {wanted}");
    }
}

/// 只露出圆角矩形里面的一笔（圆角容器上再画一遍悬停底）：和直接画那个圆角矩形一样，四个角外面不多盖一层。
/// 碰不到角的一笔直接画，也一样。
#[test]
fn a_fill_inside_a_rounded_rect_covers_exactly_that_rounded_rect() {
    let area = Rect::new(0, 0, 80, 60);
    let pill = Rect::new(10, 10, 60, 40);
    let layer = Color::rgba(0.1, 0.1, 0.1, 0.3);
    let paint = |painter: &mut Painter| painter.fill_rect(area, Color::hex(0xf0f0f0));
    let mut inside = Canvas::new(80, 60);
    {
        let mut painter = inside.painter(area);
        paint(&mut painter);
        painter.rounded(pill, 20.0, |inner| inner.fill_rect(area, layer));
        painter.rounded(pill, 20.0, |inner| {
            inner.fill_rect(Rect::new(36, 26, 8, 8), Color::hex(0x2040c0));
        });
    }
    let mut direct = Canvas::new(80, 60);
    {
        let mut painter = direct.painter(area);
        paint(&mut painter);
        painter.fill_rounded_rect(pill, 20.0, layer);
        painter.fill_rect(Rect::new(36, 26, 8, 8), Color::hex(0x2040c0));
    }
    for (got, wanted) in inside.pixels().iter().zip(direct.pixels()) {
        assert!(got.abs_diff(*wanted) <= 1, "{got} 对 {wanted}");
    }
}

/// 转了四分之一圈的蒙版：每个像素正好落到转四分之一圈该去的地方（取的点正好在格子中心上），框外不动。
#[test]
fn a_quarter_turned_mask_moves_each_pixel_a_quarter_turn() {
    let area = Rect::new(0, 0, 40, 40);
    let frame = Rect::new(8, 8, 24, 24);
    let paint = |canvas: &mut Canvas, turn: f32| {
        let mut painter = canvas.painter(area);
        painter.fill_rect(area, Color::hex(0xf0f0f0));
        // 不对称的一笔：转没转、往哪边转都看得出来。
        painter.draw_cached_turned(3, frame, turn, Color::hex(0x2040c0), |inner, _| {
            let stroke = [(4.0, 4.0), (4.0, 20.0), (14.0, 20.0)];
            inner.draw_polyline(&stroke, 3.0, Color::hex(0xffffff));
        });
    };
    let mut upright = Canvas::new(40, 40);
    paint(&mut upright, 0.0);
    let mut turned = Canvas::new(40, 40);
    paint(&mut turned, std::f32::consts::FRAC_PI_2);
    let pixel = |canvas: &Canvas, x: i32, y: i32| {
        let at = (y * 40 + x) as usize * 4;
        canvas.pixels()[at..at + 4].to_vec()
    };
    for y in 0..40 {
        for x in 0..40 {
            // 顺时针转四分之一圈：框里第 (u, v) 格去了 (宽 - 1 - v, u)。
            let (a, b) = (x - frame.x, y - frame.y);
            let from = match frame.contains(f64::from(x), f64::from(y)) {
                true => (frame.x + b, frame.y + frame.width - 1 - a),
                false => (x, y),
            };
            let (got, wanted) = (pixel(&turned, x, y), pixel(&upright, from.0, from.1));
            for (got, wanted) in got.iter().zip(&wanted) {
                assert!(got.abs_diff(*wanted) <= 1, "({x}, {y})：{got} 对 {wanted}");
            }
        }
    }
    assert_ne!(turned.pixels(), upright.pixels(), "真转了");
}

/// 一帧里不挨着的几块（有的在同样几行上、左右挨着）用一个 [`Canvas::painting`] 一起画，和一块块分开画
/// 一模一样，几块外面一个像素都不动。
#[test]
fn several_regions_painted_together_match_painting_them_one_by_one() {
    let mut text = TextSystem::new();
    let image = Image::from_rgba(120, 80, [90, 140, 200, 255].repeat(120 * 80)).expect("尺寸对");
    let regions = [
        Rect::new(0, 0, 330, 210),
        Rect::new(330, 0, 310, 120),
        Rect::new(40, 260, 560, 90),
        Rect::new(500, 300, 140, 120),
    ];
    let area: i64 = regions.iter().map(Rect::area).sum();
    assert!(band_count(area) > 1, "几块加起来要大到切成几条画");
    let mut together = Canvas::new(SIZE.0, SIZE.1);
    {
        let mut painting = together.painting();
        for region in regions {
            scene(&mut painting.region(region), &mut text, &image);
        }
    }
    let mut apart = Canvas::new(SIZE.0, SIZE.1);
    for region in regions {
        scene(&mut apart.painter(region), &mut text, &image);
    }
    assert!(together.pixels() == apart.pixels());
    let outside = (SIZE.0 as usize * 230 + 620) * 4;
    assert_eq!(
        &together.pixels()[outside..outside + 4],
        &[0; 4],
        "几块外面不动"
    );
}

/// 淡下去的一组拆开画（叠着的几步一层、和谁都不叠的直接淡着画）：和整组先画进一层再按浓度混上来一个
/// 像素都不差。组里有两行字（一行的字母左右叠着）、两块叠着的圆角（文件夹）、单独的方块、圆、线、阴影、图片。
#[test]
fn a_faded_group_painted_in_pieces_matches_one_layer() {
    const OPACITY: f32 = 0.4;
    let (width, height) = (360, 80);
    let area = Rect::new(0, 0, width as i32, height as i32);
    let mut text = TextSystem::new();
    let line = text.line("文件夹 Folder 0123", 15.0, FontWeight::Medium);
    let slanted = FontStyle {
        italic: true,
        ..FontStyle::default()
    };
    let touching = text.rich_line(&[("fjfTjfyf", slanted)], 22.0);
    let image = Image::from_rgba(12, 10, [200, 120, 40, 255].repeat(12 * 10)).expect("尺寸对");
    let content = |painter: &mut Painter, text: &mut TextSystem| {
        painter.fill_rounded_rect(Rect::new(8, 20, 14, 8), 2.0, Color::hex(0xd9a441));
        painter.fill_rounded_rect(Rect::new(8, 24, 30, 22), 4.0, Color::hex(0xe8b54f));
        line.draw(painter, text, 48, 26, Color::hex(0xf0f0f0));
        touching.draw(painter, text, 48, 46, Color::rgba(1.0, 1.0, 1.0, 0.7));
        painter.fill_rect(Rect::new(250, 30, 20, 20), Color::hex(0x3a86ff));
        painter.fill_circle((300.0, 40.0), 9.0, Color::hex(0xff006e));
        painter.draw_polyline(&[(320.0, 20.0), (340.0, 60.0)], 2.0, Color::hex(0x8ecae6));
        painter.draw_shadow(
            Rect::new(200, 30, 30, 20),
            2,
            6.0,
            4.0,
            Color::hex(0x000000),
        );
        painter.draw_image(&image, (150, 50), Rect::new(150, 50, 12, 10), 0.0);
    };
    let background = Color::hex(0x2b2f36);
    let mut pieces = Canvas::new(width, height);
    {
        let mut painter = pieces.painter(area);
        painter.fill_rect(area, background);
        painter.faded(area, OPACITY, |inner| content(inner, &mut text));
    }
    // 整组一层：先画在透明底上，再一个像素一个像素按浓度淡下去、混上去。
    let mut layer = Canvas::new(width, height);
    content(&mut layer.painter(area), &mut text);
    let mut wanted = Canvas::new(width, height);
    wanted.painter(area).fill_rect(area, background);
    let alpha = (OPACITY * 255.0 + 0.5) as u32;
    let mut expected = wanted.pixels().to_vec();
    for (target, source) in expected
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(layer.pixels().as_chunks::<4>().0)
    {
        let source = scale_channels(u32::from_le_bytes(*source), alpha);
        let keep = 255 - (source >> 24);
        *target = (source + scale_channels(u32::from_le_bytes(*target), keep)).to_le_bytes();
    }
    assert!(pieces.pixels() == expected.as_slice());
}
