//! 显卡画的和 CPU 画的逐像素比：同一份记录，差别只在抗锯齿边上一两档。

use std::sync::Arc;

use tondo::{
    Axis, Canvas, Color, Damage, Decorated, FontWeight, Frame, FrameGeometry, Frost, Image,
    PaintTarget, Painter, Rect, Shift, Size, TextSystem, WindowPixels,
};

use crate::present::Look;
use crate::{GpuCanvas, GpuContext, Placement};

/// 直接交给合成器的那几张图。
#[path = "image_ring_tests.rs"]
mod image_ring;

const SIZE: (u32, u32) = (320, 200);

/// 测试用的显卡：要省电的那块（不为跑测试唤醒独显）；没有能用的显卡时这些测试跳过。
fn context() -> Option<Arc<GpuContext>> {
    match GpuContext::new(wgpu::PowerPreference::LowPower) {
        Ok(context) => Some(context),
        Err(error) => {
            eprintln!("没有能用的显卡，跳过：{error}");
            None
        }
    }
}

/// 在两块画布上各画一遍，返回（CPU 的像素，显卡的像素）。
fn both(
    context: Arc<GpuContext>,
    mut draw: impl FnMut(&mut dyn PaintTarget),
) -> (Vec<u8>, Vec<u8>) {
    let mut cpu = Canvas::new(SIZE.0, SIZE.1);
    draw(&mut cpu);
    let mut gpu = GpuCanvas::new(context, SIZE.0, SIZE.1);
    draw(&mut gpu);
    (cpu.pixels().to_vec(), gpu.read_pixels())
}

/// 每个通道差不超过 `tolerance`；不一样的打出头几个。
fn assert_close(cpu: &[u8], gpu: &[u8], tolerance: u8) {
    assert_close_sized(cpu, gpu, SIZE.0, tolerance);
}

fn assert_close_sized(cpu: &[u8], gpu: &[u8], width: u32, tolerance: u8) {
    assert_eq!(cpu.len(), gpu.len());
    let width = width as usize;
    let bad: Vec<String> = cpu
        .chunks(4)
        .zip(gpu.chunks(4))
        .enumerate()
        .filter(|(_, (a, b))| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > tolerance))
        .take(8)
        .map(|(index, (a, b))| {
            format!(
                "({}, {}) CPU {a:?} 显卡 {b:?}",
                index % width,
                index / width
            )
        })
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn whole(target: &mut dyn PaintTarget, paint: impl FnOnce(&mut Painter)) {
    let bounds = target.bounds();
    let mut painting = target.painting();
    paint(&mut painting.region(bounds));
}

#[test]
fn fills_rounded_shapes_and_strokes_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let (cpu, gpu) = both(context, |target| {
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0x1e2226));
            painter.fill_rect(Rect::new(10, 10, 120, 60), Color::hex(0x3a86ff));
            painter.fill_rect(Rect::new(60, 40, 120, 60), Color::rgba(1.0, 0.4, 0.1, 0.55));
            painter.fill_rounded_rect(Rect::new(200, 12, 100, 70), 18.0, Color::hex(0xf4f1ea));
            painter.fill_rounded_rect(Rect::new(20, 110, 61, 37), 30.0, Color::hex(0x2a9d8f));
            painter.fill_rounded_rect_scaled(
                Rect::new(100, 110, 90, 50),
                14.0,
                (0.93, 0.97),
                Color::rgba(0.9, 0.3, 0.5, 0.8),
            );
            painter.fill_rounded_edges([210.3, 100.6, 300.2, 150.4], 12.0, Color::hex(0xffb703));
            painter.stroke_rounded_rect(
                Rect::new(205, 160, 90, 30),
                10.0,
                1.5,
                Color::hex(0xffffff),
            );
            painter.stroke_rounded_rect_scaled(
                Rect::new(110, 165, 70, 28),
                8.0,
                0.95,
                2.0,
                Color::rgba(0.2, 0.8, 0.4, 0.7),
            );
            // 裁剪框只露出一半的圆角块。
            painter
                .clipped(Rect::new(0, 150, 60, 50))
                .fill_rounded_rect(Rect::new(30, 160, 60, 40), 16.0, Color::hex(0xe76f51));
        });
    });
    assert_close(&cpu, &gpu, 2);
}

/// 滚动：画布说还要重画哪一块（CPU 的挪好像素只剩一条，显卡的整块），重画完两边一样。
#[test]
fn scrolling_repaints_what_the_canvas_asks_for_and_matches_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let list = Rect::new(10, 20, 290, 170);
    let rows = |painter: &mut Painter, scrolled: i32| {
        painter.clear(list, Color::hex(0x101418));
        for row in 0..14 {
            let color = Color::rgba(0.2 + row as f32 * 0.05, 0.5, 0.8, 1.0);
            let bar = Rect::new(20, 24 + row * 18 - scrolled, 200, 14);
            painter.fill_rounded_rect(bar, 6.0, color);
        }
    };
    let (cpu, gpu) = both(context, |target| {
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0x3a86ff));
            rows(&mut painter.clipped(list), 0);
        });
        let left = target.shift_pixels(
            list,
            Shift {
                axis: Axis::Vertical,
                by: -30,
            },
        );
        let mut painting = target.painting();
        rows(&mut painting.region(left), 30);
    });
    assert_close(&cpu, &gpu, 2);
}

fn gradient(width: u32, height: u32, alpha: u8) -> Image {
    let rgba = (0..width * height)
        .flat_map(|index| {
            let (x, y) = (index % width, index / width);
            [
                (x * 255 / width) as u8,
                (y * 255 / height) as u8,
                140,
                alpha,
            ]
        })
        .collect();
    Image::from_rgba(width, height, rgba).expect("尺寸对")
}

#[test]
fn text_icons_and_images_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let mut text = TextSystem::new();
    let line = text.line("Tondo 显卡 画字 Ag", 15.0, FontWeight::Regular);
    let bold = text.line("文件管理器", 22.0, FontWeight::Bold);
    let photo = gradient(90, 60, 255);
    let glass = gradient(50, 50, 120);
    let (cpu, gpu) = both(context, |target| {
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0x1e2226));
            line.draw(painter, &mut text, 8, 6, Color::hex(0xf4f1ea));
            bold.draw(painter, &mut text, 8, 28, Color::rgba(0.4, 0.8, 1.0, 0.8));
            // 同一个图标画两回（第二回从图集里取），一回换个颜色。
            for (x, color) in [(10, Color::hex(0xffb703)), (40, Color::hex(0x8ecae6))] {
                painter.draw_cached(7, Rect::new(x, 64, 24, 24), color, |icon, frame| {
                    icon.fill_rounded_rect(frame, 6.0, Color::hex(0xffffff));
                });
            }
            painter.draw_image(&photo, (90, 60), Rect::new(90, 60, 90, 60), 0.0);
            painter.draw_image(&photo, (200, 60), Rect::new(200, 60, 90, 60), 14.0);
            // 只露出一部分、半透明叠在上面。
            painter.draw_image(&photo, (20, 110), Rect::new(40, 120, 50, 40), 8.0);
            painter.draw_image(&glass, (120, 100), Rect::new(120, 100, 50, 50), 0.0);
            painter.clipped(Rect::new(0, 170, 160, 30)).draw_image(
                &photo,
                (100, 150),
                Rect::new(100, 150, 90, 60),
                10.0,
            );
        });
    });
    assert_close(&cpu, &gpu, 2);
}

/// 一帧要的图标比图集放得下的多：图集半路换大的，前面已经贴上的不受影响。
#[test]
fn icons_overflowing_the_atlas_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let (cpu, gpu) = both(context, |target| {
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0x101418));
            for key in 0..40u64 {
                let at = (key as i32 * 7) % 120;
                let color = Color::rgba(0.2 + key as f32 / 60.0, 0.5, 0.9 - key as f32 / 60.0, 1.0);
                let frame = Rect::new(at, at / 2, 200, 190);
                // 实心的：40 层半透明的边叠在一起，两边各自每层取整的差会攒到 3 档。
                painter.draw_cached(key, frame, color, |icon, frame| {
                    icon.fill_rounded_rect(frame, 20.0 + key as f32, Color::hex(0xffffff));
                });
            }
        });
    });
    assert_close(&cpu, &gpu, 2);
}

#[test]
fn shadows_lines_circles_and_arcs_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let (cpu, gpu) = both(context, |target| {
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0xeceff1));
            // 大卡片（角查表）、对话框那样的小卡片宽阴影（角连成一片）；卡片半透明，露出没跳过的那圈。
            let card = Rect::new(20, 20, 130, 90);
            painter.draw_shadow(card, 4, 12.0, 6.0, Color::rgba(0.0, 0.0, 0.0, 0.35));
            painter.fill_rounded_rect(card, 12.0, Color::rgba(1.0, 1.0, 1.0, 0.7));
            let dialog = Rect::new(200, 40, 60, 40);
            painter.draw_shadow(dialog, 8, 10.0, 18.0, Color::rgba(0.1, 0.1, 0.3, 0.5));
            painter.fill_rounded_rect(dialog, 10.0, Color::hex(0xffffff));
            painter.draw_polyline(
                &[(30.0, 150.0), (40.5, 161.0), (62.0, 136.0)],
                3.0,
                Color::rgba(0.1, 0.6, 0.3, 0.8),
            );
            painter.draw_polyline(&[(80.0, 140.0), (120.0, 175.0)], 1.25, Color::hex(0x333333));
            painter.fill_circle((160.5, 155.0), 14.0, Color::hex(0x3a86ff));
            painter.stroke_circle((210.0, 155.0), 16.0, 2.5, Color::rgba(0.9, 0.2, 0.2, 0.9));
            painter.stroke_arc(
                (270.0, 155.0),
                18.0,
                4.0,
                (-std::f32::consts::FRAC_PI_2, 4.0),
                Color::hex(0x6a4c93),
            );
        });
    });
    assert_close(&cpu, &gpu, 2);
}

/// 淡入淡出的组（叠在一起的不互相透、组里套组、几个组分块画进一层），和背景模糊（大的缩小了做、小的不缩、
/// 只模糊裁剪框里的、圆角上混一半、盖一层颜色），前后都接着画。
#[test]
fn faded_groups_and_backdrop_blur_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let mut text = TextSystem::new();
    let line = text.line("淡出的条目 Fade", 14.0, FontWeight::Regular);
    let photo = gradient(80, 50, 255);
    let (cpu, gpu) = both(context, |target| {
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0x20242a));
            painter.fill_rect(Rect::new(0, 0, 160, 100), Color::hex(0xf4a261));
            painter.fill_circle((200.0, 60.0), 40.0, Color::hex(0x2a9d8f));
            for (row, opacity) in [(0, 0.35_f32), (1, 0.7), (2, 0.5)] {
                let item = Rect::new(10, 110 + row * 28, 180, 24);
                painter.faded(item, opacity, |inside| {
                    inside.fill_rounded_rect(item, 6.0, Color::hex(0x3a86ff));
                    line.draw(
                        inside,
                        &mut text,
                        item.x + 8,
                        item.y + 3,
                        Color::hex(0xffffff),
                    );
                    // 组里套组：只露出组里的那一块。
                    inside.faded(Rect::new(150, item.y, 60, 24), 0.5, |nested| {
                        nested.fill_rect(Rect::new(140, item.y + 4, 80, 16), Color::hex(0xffb703));
                    });
                });
            }
            painter.faded(Rect::new(220, 120, 90, 70), 0.6, |inside| {
                inside.draw_image(&photo, (225, 125), Rect::new(225, 125, 80, 50), 10.0);
                // 组里的模糊不画。
                inside.blur_behind(Rect::new(230, 130, 40, 30), 6.0, Frost::new(5.0));
            });
            // 和前面的组重叠：在层上另占一块。
            painter.faded(Rect::new(150, 100, 100, 60), 0.5, |inside| {
                inside.fill_rounded_rect(Rect::new(150, 100, 100, 60), 12.0, Color::hex(0x8338ec));
            });
            // 盖一层颜色（浮在内容上的顶栏）。
            painter.blur_behind(
                Rect::new(120, 30, 120, 60),
                14.0,
                Frost::new(9.0).tint(Color::hex(0xf8f8f6).with_alpha(0.9), 0.5),
            );
            painter.faded(Rect::new(130, 40, 60, 30), 0.8, |inside| {
                inside.fill_rect(Rect::new(130, 40, 60, 30), Color::hex(0x06d6a0));
            });
            painter.blur_behind(Rect::new(20, 60, 50, 30), 8.0, Frost::new(2.0));
            // 边上渐渐糊开的，里面再放一块别的颜色的。
            let pane = Rect::new(8, 130, 60, 50);
            let haze = Frost::new(7.0).tint(Color::hex(0x20242a), 0.4);
            let haze = haze.feather(22.0).around(pane.inset(12));
            painter.blur_behind(Rect::new(-30, 100, 130, 130), 0.0, haze);
            let amber = Frost::new(7.0).tint(Color::hex(0xffb703), 0.3);
            painter.blur_again(pane, 12.0, amber);
            painter.clipped(Rect::new(0, 0, 160, 200)).blur_behind(
                Rect::new(130, 120, 60, 60),
                12.0,
                Frost::new(6.0),
            );
            painter.stroke_rounded_rect(
                Rect::new(120, 30, 120, 60),
                14.0,
                1.0,
                Color::hex(0xffffff),
            );
        });
        // 下一帧只有玻璃上面的变了：补一块，用上一帧最后糊好的那一份。
        let patch = Rect::new(125, 118, 30, 40);
        let mut painting = target.painting();
        let mut painter = painting.region(patch);
        painter.fill_rect(patch, Color::hex(0x20242a));
        painter.blur_again(Rect::new(130, 120, 60, 60), 12.0, Frost::new(6.0));
    });
    assert_close(&cpu, &gpu, 2);
}

/// 只露出圆角矩形里面的组（圆角容器上再画一遍悬停底）：圆的、胶囊、小圆角，组里有半透明的底和字。
#[test]
fn rounded_groups_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let mut text = TextSystem::new();
    let line = text.line("悬停 Hover", 14.0, FontWeight::Regular);
    let (cpu, gpu) = both(context, |target| {
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0xf4f4f2));
            let layer = Color::rgba(0.1, 0.1, 0.1, 0.07);
            for (rect, radius) in [
                (Rect::new(20, 20, 77, 77), 38.5),
                (Rect::new(120, 30, 160, 40), 20.0),
                (Rect::new(40, 120, 240, 60), 12.0),
            ] {
                painter.fill_rect(Rect::new(0, 0, 320, 200), layer);
                painter.fill_rounded_rect(rect, radius, Color::hex(0xdddddd));
                painter.rounded(rect, radius, |inside| {
                    inside.fill_rounded_rect(Rect::new(0, 0, 320, 200), 10.0, layer);
                    line.draw(
                        inside,
                        &mut text,
                        rect.x + 6,
                        rect.y + 4,
                        Color::hex(0x202020),
                    );
                });
            }
        });
    });
    assert_close(&cpu, &gpu, 2);
}

/// 圆角里面整块换掉的（半透明的底上更透的面板、叠着的选中块）：整像素对齐的、边在小数像素上的、只露出一角的、只换
/// 几成的。
#[test]
fn replaced_rounded_rects_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let (cpu, gpu) = both(context, |target| {
        whole(target, |painter| {
            let glass = Color::hex(0x3366aa).with_alpha(0.5);
            painter.clear(
                Rect::new(0, 0, 320, 200),
                Color::hex(0xffffff).with_alpha(0.92),
            );
            painter.replace_rounded_rect(Rect::new(10, 10, 100, 180), 14.0, glass);
            painter.replace_rounded_edges([130.3, 20.0, 219.6, 50.4], 9.0, glass);
            painter.replace_rounded_edges([200.0, 24.2, 260.0, 46.0], 0.0, glass);
            painter.replace_rounded_rect(Rect::new(230, 60, 80, 24), 12.0, glass);
            painter
                .clipped(Rect::new(130, 90, 60, 50))
                .replace_rounded_rect(Rect::new(140, 80, 160, 100), 20.0, glass);
            painter.fill_rect(Rect::new(200, 100, 110, 45), Color::hex(0x202020));
            for (top, strength) in [(96, 0.3), (130, 0.8)] {
                let fading = Rect::new(206, top, 90, 30);
                painter.replace_rounded_rect_partly(fading, 10.0, glass, strength);
            }
        });
    });
    assert_close(&cpu, &gpu, 2);
}

/// 转着的图标（刷新的箭头一直转）：几个角度、贴着裁剪框的，都和 CPU 路一样。
#[test]
fn turned_masks_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let (cpu, gpu) = both(context, |target| {
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0xf4f4f2));
            for (index, turn) in [0.3_f32, 1.0, 2.2, 3.9, 5.5].into_iter().enumerate() {
                let frame = Rect::new(20 + index as i32 * 56, 40, 40, 40);
                painter.draw_cached_turned(11, frame, turn, Color::hex(0x2040c0), |icon, _| {
                    let white = Color::hex(0xffffff);
                    icon.stroke_arc((20.0, 20.0), 14.0, 3.0, (0.4, 4.6), white);
                    icon.draw_polyline(&[(30.0, 6.0), (34.0, 14.0), (26.0, 16.0)], 3.0, white);
                });
            }
            // 存好的那张，只露出一条。
            let mut clipped = painter.clipped(Rect::new(0, 120, 320, 30));
            let frame = Rect::new(60, 110, 40, 40);
            clipped.draw_cached_turned(11, frame, 0.8, Color::hex(0x202020), |_, _| {});
        });
    });
    assert_close(&cpu, &gpu, 2);
}

/// CPU 那一路画出来的整个面：`paint` 画的内容，盖上外框。
fn framed_by_cpu(decorated: &Decorated, paint: impl FnOnce(&mut dyn PaintTarget)) -> Vec<u8> {
    let surface = decorated.frame.surface_size();
    let mut pixels = vec![0; surface.width as usize * surface.height as usize * 4];
    let content = decorated.frame.content();
    let mut window = WindowPixels::default();
    let size = (content.width as u32, content.height as u32);
    window.place(size, Some(decorated));
    window.paint(&mut pixels, Some(decorated), |target| {
        paint(target);
        Damage::default()
    });
    pixels
}

/// 交画面时画的窗口外框（内容外面的阴影、圆角外切掉露出阴影、边框）和 CPU 路合成的一样；没有外框时原样
/// （面比画布小时从画布上对应的那块拷）。
#[test]
fn the_window_frame_matches_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let content = Size {
        width: 200,
        height: 120,
    };
    let geometry = FrameGeometry {
        margin: 24,
        radius: 14.0,
        sigma: 10.0,
        offset: 4,
        border: 1.0,
    };
    let frame = Frame::new(content, geometry);
    let (border, shadow) = (
        Color::rgba(0.0, 0.0, 0.0, 0.2),
        Color::rgba(0.0, 0.0, 0.0, 0.4),
    );
    let paint = |target: &mut dyn PaintTarget| {
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 200, 120), Color::hex(0xf4f1ea));
            painter.fill_rect(Rect::new(0, 0, 200, 30), Color::hex(0x3a86ff));
        });
    };
    let decorated = Decorated {
        frame: &frame,
        border,
        shadow,
    };
    let (expected, surface) = (framed_by_cpu(&decorated, paint), frame.surface_size());
    let mut cpu = Canvas::new(content.width, content.height);
    paint(&mut cpu);

    let mut gpu = GpuCanvas::new(Arc::clone(&context), content.width, content.height);
    paint(&mut gpu);
    let presented = |placement: Placement, (width, height): (u32, u32)| {
        let look = Look::new(placement, (width, height), gpu.bounds());
        let target = context.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let buffer = Look::buffer(&context.device);
        look.write(&context.queue, &buffer);
        let view = target.create_view(&Default::default());
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let mut renderer = context.renderer.lock().unwrap();
        renderer.present(&view, format, &gpu.texture().view, &buffer);
        drop(renderer);
        crate::canvas::read_texture(&context, &target)
    };
    let placement = Placement::Framed {
        frame: &frame,
        border,
        shadow,
    };
    let framed = presented(placement, (surface.width, surface.height));
    assert_close_sized(&expected, &framed, surface.width, 2);
    let plain = presented(Placement::Plain { origin: (0, 0) }, (200, 120));
    assert_close_sized(cpu.pixels(), &plain, content.width, 0);
    // 面只盖画布右下的一块（没有混合器时只交菜单本身）。
    let corner = presented(Placement::Plain { origin: (50, 30) }, (150, 90));
    assert_close_sized(&cpu.region(Rect::new(50, 30, 150, 90)), &corner, 150, 0);
}

/// 一层放不下的组等前面那批贴完再画进去（下一批）；背景模糊往中转纹理里拷过底下的像素，模糊后面的组另起一批
/// （不然会画进还没贴回去的那块里）。
#[test]
fn groups_refilling_the_layer_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let (cpu, gpu) = both(context, |target| {
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0x20242a));
            painter.fill_circle((160.0, 100.0), 80.0, Color::hex(0x2a9d8f));
            let small = Rect::new(0, 0, 40, 20);
            painter.faded(small, 0.7, |inside| {
                inside.fill_rect(small, Color::hex(0xffffff))
            });
            painter.blur_behind(Rect::new(120, 30, 120, 60), 10.0, Frost::new(6.0));
            // 和模糊前那个小组同一批的话，会分到紧挨着它的那块，盖到模糊拷过像素的地方。
            let after = Rect::new(60, 60, 160, 80);
            painter.faded(after, 0.6, |inside| {
                inside.fill_rounded_rect(after, 16.0, Color::hex(0x8338ec));
            });
            // 每个都差不多和画布一样大：一层只放得下一个。
            for (shift, color) in [(0, 0xe76f51), (12, 0xf4a261), (24, 0xe9c46a)] {
                let area = Rect::new(4 + shift, 4 + shift, 280, 160);
                painter.faded(area, 0.5, |inside| {
                    inside.fill_rounded_rect(area, 20.0, Color::hex(color));
                    inside.fill_rect(area.inset(30), Color::hex(0x264653));
                });
            }
        });
    });
    assert_close(&cpu, &gpu, 2);
}

/// 小图分块放进共用的页、大图自己一张；图片没了腾出的那块给后来的图用（地址被新图重用时也认得出不是同一张）。
#[test]
fn images_coming_and_going_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let big = gradient(640, 400, 255);
    let (cpu, gpu) = both(context, |target| {
        let first = gradient(60, 40, 255);
        let second = gradient(70, 50, 200);
        whole(target, |painter| {
            painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0x101418));
            painter.draw_image(&first, (10, 10), Rect::new(10, 10, 60, 40), 0.0);
            painter.draw_image(&second, (80, 10), Rect::new(80, 10, 70, 50), 8.0);
            painter.draw_image(&big, (-100, -50), Rect::new(0, 100, 320, 100), 12.0);
        });
        drop(first);
        // 下一帧只重画上面那条：换一张新的小图。
        let third = Image::from_rgba(
            60,
            40,
            (0..60 * 40)
                .flat_map(|index| [200, (index % 256) as u8, 40, 255])
                .collect(),
        )
        .expect("尺寸对");
        let strip = Rect::new(0, 0, 320, 100);
        let mut painting = target.painting();
        let mut painter = painting.region(strip);
        painter.clear(strip, Color::hex(0x101418));
        painter.draw_image(&third, (10, 10), Rect::new(10, 10, 60, 40), 0.0);
        painter.draw_image(&second, (80, 10), Rect::new(80, 10, 70, 50), 8.0);
    });
    assert_close(&cpu, &gpu, 2);
}

/// 画的时候才缩的图：放大、缩小、只取一块，在图集里和自己一张的，都和 CPU 缩的一样；不再画了的原图放掉以后，后面的照样对。
#[test]
fn images_scaled_while_painting_match_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let small = gradient(90, 60, 255);
    let glass = gradient(120, 120, 120);
    let large = gradient(1200, 900, 255);
    let background = Color::hex(0x101418);
    let (cpu, gpu) = both(context, |target| {
        for step in 0..3 {
            whole(target, |painter| {
                painter.clear(Rect::new(0, 0, 320, 200), background);
                let grown = Rect::new(-20, 10, 160 + 7 * step, 107 + 5 * step);
                painter.draw_image_region(&small, small.whole(), grown, grown, 14.0);
                let shrunk = Rect::new(150, 5, 101 - 9 * step, 101 - 9 * step);
                painter.draw_image_region(&glass, glass.whole(), shrunk, shrunk, 0.0);
                let cut = [200.5, 100.0, 800.0, 600.0];
                let part = Rect::new(120, 90, 180 - 30 * step, 135 - 20 * step);
                let frame = part.inset(6);
                painter.draw_image_region(&large, cut, part, frame, 10.0);
            });
        }
        // 停下来了：只画原来大小的，原图这时放掉；再动起来又传一次。
        let strip = Rect::new(0, 0, 320, 80);
        whole(target, |painter| {
            painter.clear(strip, background);
            painter.draw_image(&small, (4, 4), Rect::new(4, 4, 90, 60), 0.0);
        });
        whole(target, |painter| {
            let again = Rect::new(200, 0, 100, 75);
            painter.draw_image_region(&large, large.whole(), again, again, 0.0);
        });
    });
    assert_close(&cpu, &gpu, 3);
}

/// 一帧 nv12（BT.709 有限范围）：每个亮度采样、每对色度采样照给的算。
fn video(
    (width, height): (u32, u32),
    luma: impl Fn(u32, u32) -> u8,
    chroma: impl Fn(u32, u32) -> [u8; 2],
) -> tondo::VideoFrame {
    use tondo::video::{ColorParams, SampleDepth};
    let (kr, kb) = (0.2126_f32, 0.0722_f32);
    let kg = 1.0 - kr - kb;
    let color = ColorParams {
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
        modes: [1.0, 0.0, 0.0, 0.0],
    };
    let mut bytes = Vec::new();
    for y in 0..height {
        bytes.extend((0..width).map(|x| luma(x, y)));
    }
    for y in 0..height / 2 {
        bytes.extend((0..width / 2).flat_map(|x| chroma(x, y)));
    }
    tondo::VideoFrame::new(width, height, SampleDepth::Eight, color, bytes).expect("偶数边")
}

#[test]
fn a_video_frame_is_converted_and_scaled_like_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    // 一块偏橙的（三个通道都不在两头，颜色换算错了看得出来），和一块有明暗、颜色花纹的（放大用的核、色度的位置错了看得
    // 出来）。
    let flat = video((64, 32), |_, _| 150, |_, _| [90, 170]);
    let patterned = video(
        (64, 32),
        |x, y| 60 + ((x * 37 + y * 23) % 120) as u8,
        |x, y| [100 + (x % 5 * 12) as u8, 110 + (y % 4 * 10) as u8],
    );
    for video in [flat, patterned] {
        let (cpu, gpu) = both(context.clone(), |target| {
            whole(target, |painter| {
                painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0x1e2226));
                painter.draw_video(&video, Rect::new(20, 20, 200, 160));
            });
        });
        assert_close(&cpu, &gpu, 2);
    }
}

/// 放着视频切全屏：纹理一帧接一帧地重复用，中间几帧新旧两种大小同时画着，每一帧画出来的都是它自己。
#[test]
fn frames_reusing_textures_show_themselves_at_every_size() {
    let Some(context) = context() else {
        return;
    };
    let mut cpu = Canvas::new(SIZE.0, SIZE.1);
    let mut gpu = GpuCanvas::new(context, SIZE.0, SIZE.1);
    let small = Rect::new(4, 4, 128, 64);
    let large = Rect::new(60, 80, 240, 120);
    let shown: [&[Rect]; 6] = [
        &[small],
        &[small],
        &[small, large],
        &[small, large],
        &[large],
        &[large],
    ];
    for (index, places) in (0..).zip(shown) {
        let frame = video((64, 32), |x, _| 40 + index * 30 + (x % 8) as u8, |_, _| {
            [90 + index * 10, 170 - index * 12]
        });
        let draw = |target: &mut dyn PaintTarget| {
            whole(target, |painter| {
                painter.clear(Rect::new(0, 0, 320, 200), Color::hex(0x1e2226));
                for place in places {
                    painter.draw_video(&frame, *place);
                }
            });
        };
        draw(&mut cpu);
        draw(&mut gpu);
        assert_close(cpu.pixels(), &gpu.read_pixels(), 2);
    }
}
