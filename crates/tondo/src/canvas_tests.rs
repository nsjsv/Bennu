//! 画布的绘制、混色。

use super::Canvas;
use crate::raster::{div255, scale_channels};
use crate::{Axis, Color, Rect, Shift};

#[test]
fn blending_two_channels_at_once_matches_one_at_a_time() {
    for keep in 0..=255u32 {
        for value in 0..=255u32 {
            let pixel = u32::from_le_bytes([
                value as u8,
                (255 - value) as u8,
                (value / 2) as u8,
                (value | 1) as u8,
            ]);
            let expected = u32::from_le_bytes(
                pixel
                    .to_le_bytes()
                    .map(|channel| div255(u32::from(channel) * keep) as u8),
            );
            assert_eq!(
                scale_channels(pixel, keep),
                expected,
                "keep {keep} value {value}"
            );
        }
    }
}

#[test]
fn a_cached_pattern_recolors_like_drawing_it_directly() {
    let frame = Rect::new(10, 10, 24, 24);
    let draw = |painter: &mut crate::Painter, frame: Rect, color: Color| {
        painter.fill_circle((frame.x as f32 + 12.0, frame.y as f32 + 12.0), 9.5, color);
    };
    for color in [Color::hex(0x3366cc), Color::rgba(0.9, 0.2, 0.1, 0.6)] {
        let mut direct = Canvas::new(48, 48);
        draw(&mut direct.painter(direct.bounds()), frame, color);
        let mut cached = Canvas::new(48, 48);
        let bounds = cached.bounds();
        cached
            .painter(bounds)
            .draw_cached(7, frame, color, |painter, local| {
                draw(painter, local, Color::hex(0xffffff))
            });
        for (got, wanted) in cached.pixels().iter().zip(direct.pixels()) {
            assert!(got.abs_diff(*wanted) <= 1, "{got} 对 {wanted}");
        }
    }
}

#[test]
fn div255_matches_rounded_division() {
    for value in 0..=255 * 255 {
        assert_eq!(div255(value), (value + 127) / 255, "{value}");
    }
}

#[test]
fn painting_never_leaves_the_clip() {
    let mut canvas = Canvas::new(40, 40);
    let clip = Rect::new(10, 10, 10, 10);
    {
        let mut painter = canvas.painter(clip);
        painter.fill_rect(Rect::new(0, 0, 40, 40), Color::hex(0xffffff));
        painter.fill_rounded_rect(Rect::new(0, 0, 40, 40), 12.0, Color::hex(0xff0000));
        painter.draw_cached(
            1,
            Rect::new(5, 5, 30, 30),
            Color::hex(0x00ff00),
            |inner, local| {
                inner.fill_rect(local, Color::hex(0xffffff));
            },
        );
    }
    for y in 0..40 {
        for x in 0..40 {
            let inside = clip.contains(f64::from(x) + 0.5, f64::from(y) + 0.5);
            assert_eq!(canvas.rgba_at(x, y) != [0; 4], inside, "({x}, {y})");
        }
    }
}

#[test]
fn rounded_rect_corners_are_partially_covered_and_edges_solid() {
    let mut canvas = Canvas::new(40, 40);
    let shape = Rect::new(0, 0, 40, 40);
    canvas
        .painter(shape)
        .fill_rounded_rect(shape, 10.0, Color::hex(0xffffff));
    assert_eq!(canvas.rgba_at(0, 0)[3], 0, "角外");
    assert_eq!(canvas.rgba_at(20, 0)[3], 255, "上边中间");
    assert_eq!(canvas.rgba_at(0, 20)[3], 255, "左边中间");
    let partial = (0..20).any(|y| (1..255).contains(&canvas.rgba_at(0, y)[3]));
    assert!(partial, "角的边上应有部分覆盖的像素");
}

/// 查表画的和逐个像素算的覆盖率一样：大小卡片、奇数宽高、胶囊、半露在裁剪框外的都是。
#[test]
fn corner_masks_match_per_pixel_coverage() {
    let cases = [
        (Rect::new(3, 2, 60, 30), 10.0, Rect::new(0, 0, 70, 40)),
        (Rect::new(1, 1, 41, 35), 12.0, Rect::new(0, 0, 70, 40)),
        (Rect::new(2, 3, 64, 36), 18.0, Rect::new(0, 0, 70, 40)),
        (Rect::new(5, 4, 33, 21), 4.0, Rect::new(10, 8, 20, 30)),
    ];
    for (rect, radius, clip) in cases {
        let mut canvas = Canvas::new(70, 40);
        canvas
            .painter(clip)
            .fill_rounded_rect(rect, radius, Color::hex(0xffffff));
        let shape = crate::corner::RoundedShape::new(rect, radius, 0.0);
        for y in 0..40 {
            for x in 0..70 {
                let inside = clip.contains(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let expected = if inside {
                    (shape.coverage(x, y) * 255.0 + 0.5) as u8
                } else {
                    0
                };
                assert_eq!(
                    canvas.rgba_at(x as u32, y as u32)[3],
                    expected,
                    "{rect:?} r{radius}，({x}, {y})"
                );
            }
        }
    }
}

/// 圆角里面整块换掉：里面就是新颜色（比原来的底还透也行），角外不动，边上从原来的过渡到新的；同一块再换一遍，里面
/// 不会越叠越实。整像素对齐的查表画，边在小数像素上的逐个算，对齐时两种画出来一样。
#[test]
fn replacing_a_rounded_rect_swaps_the_ground_instead_of_piling_on_it() {
    let area = Rect::new(0, 0, 60, 40);
    let (ground, glass) = (
        Color::hex(0xffffff).with_alpha(0.92),
        Color::hex(0x808080).with_alpha(0.6),
    );
    let panel = Rect::new(8, 6, 44, 28);
    let painted = |paint: &dyn Fn(&mut crate::Painter)| {
        let mut canvas = Canvas::new(60, 40);
        {
            let mut painter = canvas.painter(area);
            painter.clear(area, ground);
            paint(&mut painter);
        }
        canvas
    };
    let once = painted(&|painter| painter.replace_rounded_rect(panel, 12.0, glass));
    let plain = |color: Color| painted(&|painter| painter.clear(area, color)).rgba_at(30, 20);
    assert_eq!(once.rgba_at(30, 20), plain(glass), "里面");
    assert_eq!(once.rgba_at(8, 6), plain(ground), "角外");
    let (thin, solid) = (plain(glass)[3], plain(ground)[3]);
    let partial = (8..20).any(|x| (thin + 1..solid).contains(&once.rgba_at(x, 7)[3]));
    assert!(partial, "角的边上从底过渡到面板");
    let twice = painted(&|painter| {
        painter.replace_rounded_rect(panel, 12.0, glass);
        painter.replace_rounded_rect(panel, 12.0, glass);
    });
    assert_eq!(twice.rgba_at(30, 20), once.rgba_at(30, 20));
    let nudged = painted(&|painter| {
        painter.replace_rounded_edges([8.002, 6.0, 52.0, 34.0], 12.0, glass);
    });
    for (got, wanted) in nudged.pixels().iter().zip(once.pixels()) {
        assert!(got.abs_diff(*wanted) <= 2, "{got} 对 {wanted}");
    }
}

/// 只换几成的正好在原来的和换上去的中间：底下的花样露出剩下的几成，不是一开始就整个没了。整像素对齐的和边在小数
/// 像素上的都是。
#[test]
fn replacing_partly_leaves_the_rest_of_what_was_there() {
    let area = Rect::new(0, 0, 60, 40);
    let panel = Rect::new(8, 6, 44, 28);
    let (striped, glass) = (
        Color::hex(0xe0e0e0).with_alpha(0.92),
        Color::hex(0x3366aa).with_alpha(0.6),
    );
    let painted = |paint: &dyn Fn(&mut crate::Painter)| {
        let mut canvas = Canvas::new(60, 40);
        {
            let mut painter = canvas.painter(area);
            painter.clear(area, striped);
            paint(&mut painter);
        }
        canvas
    };
    let before = painted(&|_| {});
    let edges = [8.0, 6.0, 52.0, 34.0];
    let after = painted(&|painter| painter.replace_rounded_edges(edges, 12.0, glass));
    for strength in [0.25_f32, 0.5, 0.9] {
        let aligned = painted(&|painter| {
            painter.replace_rounded_rect_partly(panel, 12.0, glass, strength);
        });
        let halfway = before.pixels().iter().zip(after.pixels());
        for (got, (before, after)) in aligned.pixels().iter().zip(halfway) {
            let (before, after) = (f32::from(*before), f32::from(*after));
            let wanted = before + (after - before) * strength;
            assert!(
                (f32::from(*got) - wanted).abs() <= 2.0,
                "换 {strength}：{got} 对 {wanted}"
            );
        }
    }
}

/// 描边整段算的部分、整像素宽的查表画的，都和逐个像素算「外框减内框」一样：大圆角、胶囊、比圆角还窄的也是。
#[test]
fn stroke_spans_match_per_pixel_coverage() {
    for (rect, radius, width) in [
        (Rect::new(3, 2, 60, 30), 10.0, 1.0),
        (Rect::new(5, 4, 50, 33), 14.0, 2.0),
        (Rect::new(2, 2, 40, 20), 3.0, 1.5),
        (Rect::new(2, 2, 66, 36), 32.0, 1.0),
        (Rect::new(10, 5, 30, 12), 6.0, 1.0),
        (Rect::new(20, 10, 9, 25), 8.0, 1.0),
    ] {
        let mut canvas = Canvas::new(70, 40);
        canvas.painter(Rect::new(0, 0, 70, 40)).stroke_rounded_rect(
            rect,
            radius,
            width,
            Color::hex(0xffffff),
        );
        let outer = crate::corner::RoundedShape::new(rect, radius, 0.0);
        let inner = crate::corner::RoundedShape::new(rect, (radius - width).max(0.0), width);
        for y in 0..40 {
            for x in 0..70 {
                let coverage = outer.coverage(x, y) * (1.0 - inner.coverage(x, y));
                let expected = Color::hex(0xffffff).premultiplied(coverage)[3];
                assert_eq!(
                    canvas.rgba_at(x as u32, y as u32)[3],
                    expected,
                    "{rect:?}，({x}, {y})"
                );
            }
        }
    }
}

/// 边在小数像素上的宽一圈（悬停底从垫满掏空成一圈、飞着的那几帧）：外框盖满、内框碰不到的那两段和中间的洞整段
/// 算，和逐个像素算「外框减内框」一样；一圈比圆角还宽、洞只剩一条缝、洞没了的也是。
#[test]
fn thick_fractional_rings_match_per_pixel_coverage() {
    for (edges, radius, width) in [
        ([3.3, 2.6, 63.4, 35.7], 12.0, 9.5),
        ([4.75, 3.25, 60.5, 30.0], 16.0, 13.25),
        ([2.5, 2.5, 66.5, 37.5], 6.0, 17.4),
        ([10.2, 5.9, 40.1, 20.3], 3.0, 7.2),
    ] {
        let mut canvas = Canvas::new(70, 40);
        canvas
            .painter(Rect::new(0, 0, 70, 40))
            .stroke_rounded_edges(edges, radius, width, Color::hex(0xffffff));
        let [left, top, right, bottom] = edges;
        let outer = crate::corner::RoundedShape::from_edges(left, top, right, bottom, radius);
        let inner = outer.inset(width, (radius - width).max(0.0));
        for y in 0..40 {
            for x in 0..70 {
                let coverage = outer.coverage(x, y) * (1.0 - inner.coverage(x, y));
                let expected = Color::hex(0xffffff).premultiplied(coverage)[3];
                assert_eq!(
                    canvas.rgba_at(x as u32, y as u32)[3],
                    expected,
                    "{edges:?} r{radius} w{width}，({x}, {y})"
                );
            }
        }
    }
}

/// 缩放的描边（按下的勾选框）：缩放 1 和不缩放画得一样；缩放时整段算的和逐个像素算的一样。
#[test]
fn scaled_strokes_match_per_pixel_coverage() {
    let rect = Rect::new(5, 4, 50, 30);
    let white = Color::hex(0xffffff);
    let stroke = |scale: Option<f32>| {
        let mut canvas = Canvas::new(70, 40);
        {
            let mut painter = canvas.painter(Rect::new(0, 0, 70, 40));
            match scale {
                Some(scale) => painter.stroke_rounded_rect_scaled(rect, 8.0, scale, 1.8, white),
                None => painter.stroke_rounded_rect(rect, 8.0, 1.8, white),
            }
        }
        canvas
    };
    assert_eq!(stroke(Some(1.0)).pixels(), stroke(None).pixels());
    for scale in [0.93, 1.013] {
        let canvas = stroke(Some(scale));
        let outer = crate::corner::RoundedShape::scaled(rect, 8.0, (scale, scale));
        let inner = outer.inset(1.8, 8.0 * scale - 1.8);
        for y in 0..40 {
            for x in 0..70 {
                let coverage = outer.coverage(x, y) * (1.0 - inner.coverage(x, y));
                assert_eq!(
                    canvas.rgba_at(x as u32, y as u32)[3],
                    white.premultiplied(coverage)[3],
                    "缩放 {scale}，({x}, {y})"
                );
            }
        }
    }
}

/// 整段填的中间（角里按这一行和曲线的交点算到哪）和逐个像素算的结果必须一样，整数边缘、小数边缘都是；小圆角、
/// 大圆角、胶囊、圆也是。
#[test]
fn interior_spans_match_per_pixel_coverage() {
    let cases = [(1.0, 1.0), (0.973, 0.973), (0.951, 0.93), (1.012, 0.968)]
        .into_iter()
        .flat_map(|scale| [3.0, 10.0, 14.0, 15.0].map(|radius| (scale, radius)));
    for (scale, radius) in cases {
        let rect = Rect::new(3, 2, 60, 30);
        let mut fast = Canvas::new(70, 40);
        fast.painter(Rect::new(0, 0, 70, 40))
            .fill_rounded_rect_scaled(rect, radius, scale, Color::hex(0xffffff));
        let shape = crate::corner::RoundedShape::scaled(rect, radius, scale);
        for y in 0..40 {
            for x in 0..70 {
                let expected = (shape.coverage(x, y) * 255.0 + 0.5) as u8;
                assert_eq!(
                    fast.rgba_at(x as u32, y as u32)[3],
                    expected,
                    "缩放 {scale:?} r{radius}，({x}, {y})"
                );
            }
        }
    }
}

/// 横着、竖着，往前、往后，挪得动的和挪出去的：挪完的像素和说好的那条露出来的一样不差，圈外的不动。
#[test]
fn shifting_moves_the_pixels_and_says_what_is_left_bare() {
    let (width, height) = (9, 7);
    let area = Rect::new(2, 1, 6, 5);
    let drawn = || {
        let mut canvas = Canvas::new(width, height);
        for y in 0..height as i32 {
            for x in 0..width as i32 {
                let color = Color::rgba(x as f32 / 10.0, y as f32 / 10.0, 0.0, 1.0);
                canvas
                    .painter(Rect::new(0, 0, width as i32, height as i32))
                    .fill_rect(Rect::new(x, y, 1, 1), color);
            }
        }
        canvas
    };
    let before = drawn();
    for axis in [Axis::Horizontal, Axis::Vertical] {
        for by in [-9, -6, -4, -1, 1, 3, 5, 9] {
            let shift = Shift { axis, by };
            let mut canvas = drawn();
            let bare = canvas.shift_pixels(area, shift);
            let kept = area.shifted(shift).intersect(area);
            assert_eq!(bare.area() + kept.area(), area.area(), "{shift:?}");
            assert!(bare.intersect(kept).is_empty(), "{shift:?}");
            let (dx, dy) = shift.offset();
            for y in 0..height as i32 {
                for x in 0..width as i32 {
                    let here = Rect::new(x, y, 1, 1);
                    let wanted = match (kept.contains_rect(here), bare.contains_rect(here)) {
                        (true, _) => before.rgba_at((x - dx) as u32, (y - dy) as u32),
                        // 露出来的那条上还有什么，由重画它的人管。
                        (false, true) => continue,
                        (false, false) => before.rgba_at(x as u32, y as u32),
                    };
                    assert_eq!(
                        canvas.rgba_at(x as u32, y as u32),
                        wanted,
                        "{shift:?} {here:?}"
                    );
                }
            }
        }
    }
}

mod corner_cost {
    use crate::Canvas;
    use crate::{Color, Frost, Rect};
    use std::time::Instant;

    /// 量圆角矩形画一个要多久（连续曲率的角最贵的就是角上那些像素）。
    #[test]
    #[ignore = "量时间用：cargo test --profile fast -p tondo rounded_rect_cost -- --ignored --nocapture"]
    fn rounded_rect_cost() {
        let mut canvas = Canvas::new(800, 600);
        let color = Color::hex(0x336699).with_alpha(0.9);
        for (label, rect, radius, count) in [
            ("卡片 400×300 r22", Rect::new(50, 50, 400, 300), 22.0, 4000),
            ("按钮 120×36 r12", Rect::new(50, 50, 120, 36), 12.0, 40000),
            ("按下缩放 120×36", Rect::new(50, 50, 120, 36), 12.0, 40000),
        ] {
            let started = Instant::now();
            for index in 0..count {
                let mut painter = canvas.painter(Rect::new(0, 0, 800, 600));
                if label.starts_with("按下") {
                    let scale = 0.955 + (index % 10) as f32 * 0.004;
                    painter.fill_rounded_rect_scaled(rect, radius, (scale, scale), color);
                } else {
                    painter.fill_rounded_rect(rect, radius, color);
                }
            }
            let each = started.elapsed().as_secs_f64() * 1e6 / count as f64;
            println!("{label:<18} 每个 {each:7.2} µs");
        }
        // 毛玻璃那块每帧要做的几样（玻璃 426×112，底图 710×200）。
        let mut canvas = Canvas::new(800, 300);
        let glass = Rect::new(150, 60, 426, 112);
        let timed = |label: &str,
                     count: u32,
                     mut work: Box<dyn FnMut(&mut Canvas)>,
                     canvas: &mut Canvas| {
            let started = Instant::now();
            for _ in 0..count {
                work(canvas);
            }
            println!(
                "{label:<18} 每次 {:7.2} µs",
                started.elapsed().as_secs_f64() * 1e6 / f64::from(count)
            );
        };
        timed(
            "模糊 σ14",
            200,
            Box::new(move |canvas| {
                canvas
                    .painter(Rect::new(0, 0, 800, 300))
                    .blur_behind(glass, 18.0, Frost::new(14.0))
            }),
            &mut canvas,
        );
        timed(
            "描边 1px",
            200,
            Box::new(move |canvas| {
                canvas
                    .painter(Rect::new(0, 0, 800, 300))
                    .stroke_rounded_rect(glass, 18.0, 1.0, Color::hex(0xffffff).with_alpha(0.3))
            }),
            &mut canvas,
        );
        timed(
            "圆 r60",
            200,
            Box::new(|canvas| {
                canvas.painter(Rect::new(0, 0, 800, 300)).fill_circle(
                    (300.0, 150.0),
                    60.0,
                    Color::hex(0xff8800),
                )
            }),
            &mut canvas,
        );
        // 窗口外框：改大小时每帧重建一次（阴影那一圈），整面合成一次。
        let started = Instant::now();
        let geometry = crate::FrameGeometry {
            margin: 28,
            radius: 14.0,
            sigma: 10.0,
            offset: 3,
            border: 1.0,
        };
        let frame = crate::Frame::new(
            crate::Size {
                width: 2560,
                height: 1440,
            },
            geometry,
        );
        println!(
            "外框重建 2560×1440   每次 {:7.2} µs",
            started.elapsed().as_secs_f64() * 1e6
        );
        let decorated = crate::Decorated {
            frame: &frame,
            border: Color::rgba(1.0, 1.0, 1.0, 0.1),
            shadow: Color::rgba(0.0, 0.0, 0.0, 0.5),
        };
        let mut window = crate::WindowPixels::default();
        window.place((2560, 1440), Some(&decorated));
        let (width, height) = window.surface_size();
        let mut target = vec![0u8; (width * height * 4) as usize];
        for name in ["头一次盖上外框", "别处变了再盖一遍"] {
            let started = Instant::now();
            window.paint(&mut target, Some(&decorated), |_| crate::Damage::default());
            println!(
                "{name}   每次 {:7.2} µs",
                started.elapsed().as_secs_f64() * 1e6
            );
        }
        timed(
            "半透明盖色",
            200,
            Box::new(move |canvas| {
                canvas.painter(Rect::new(0, 0, 800, 300)).fill_rounded_rect(
                    glass,
                    18.0,
                    Color::hex(0x202020).with_alpha(0.45),
                )
            }),
            &mut canvas,
        );
    }
}
