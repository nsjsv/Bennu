use std::collections::HashMap;

use crate::corner::{CornerMask, RoundedShape};
use crate::{Color, Rect};

/// 界面上用到的圆角就那么几种；超过这么多种（缩放倍数反复变）就清空重来，不让表无限长。
const MAX_CORNER_MASKS: usize = 64;

/// 跨帧留着的东西：省掉重复计算和每帧的大块分配。
#[derive(Default)]
pub(crate) struct PaintCaches {
    corners: CornerMasks,
    /// 模糊用的两块来回倒的缓冲区。
    pub(crate) blur: (Vec<u8>, Vec<u8>),
}

/// 算好的角的覆盖率表。连续曲率的角每个像素要算好几次幂函数，比圆弧贵几倍；同一种角在哪个
/// 矩形上都一样，所以算一次存起来，以后查表。
#[derive(Default)]
struct CornerMasks {
    masks: HashMap<(u32, u32), CornerMask>,
}

impl CornerMasks {
    fn mask_for(&mut self, shape: &RoundedShape) -> &CornerMask {
        if self.masks.len() >= MAX_CORNER_MASKS && !self.masks.contains_key(&shape.corner_key()) {
            self.masks.clear();
        }
        self.masks
            .entry(shape.corner_key())
            .or_insert_with(|| shape.corner_mask())
    }
}

/// 整个窗口的像素，预乘透明度的 RGBA，一行接一行。
///
/// 画布自己留一份完整画面，平台只把每帧变了的区域拷给系统的缓冲区：这样不管系统手里压着
/// 几个缓冲区、各自旧到哪一帧，都只拷差的那些块，不用整帧重画（按缓冲区年龄补画的写法要
/// 让每个绘制步骤都知道每个缓冲区缺什么，漏一块就是残影）。
pub struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    caches: PaintCaches,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
            caches: PaintCaches::default(),
        }
    }

    /// 尺寸变了时内容作废，调用方要整帧重画。
    pub fn resize(&mut self, width: u32, height: u32) {
        if (width, height) != (self.width, self.height) {
            let caches = std::mem::take(&mut self.caches);
            *self = Canvas::new(width, height);
            self.caches = caches;
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width as i32, self.height as i32)
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn painter(&mut self, clip: Rect) -> Painter<'_> {
        let clip = clip.intersect(self.bounds());
        Painter {
            pixels: &mut self.pixels,
            width: self.width as i32,
            clip,
            caches: &mut self.caches,
        }
    }

    /// 把 `area` 里的像素整体上下挪 `dy`（正数往下）。挪出来的空条保留旧像素，调用方负责重画。
    /// 滚动时这样只需要画新露出的一条，而不是重排、重画整个列表。
    pub fn shift_rows(&mut self, area: Rect, dy: i32) {
        let area = area.intersect(self.bounds());
        if area.is_empty() || dy == 0 || dy.abs() >= area.height {
            return;
        }
        let stride = self.width as usize * 4;
        let start = area.x as usize * 4;
        let len = area.width as usize * 4;
        let copy_row = |pixels: &mut Vec<u8>, from: i32, to: i32| {
            let from = from as usize * stride + start;
            let to = to as usize * stride + start;
            pixels.copy_within(from..from + len, to);
        };
        if dy > 0 {
            for y in (area.y + dy..area.bottom()).rev() {
                copy_row(&mut self.pixels, y - dy, y);
            }
        } else {
            for y in area.y..area.bottom() + dy {
                copy_row(&mut self.pixels, y - dy, y);
            }
        }
    }
}

/// 在画布上画东西，所有绘制都被限制在 `clip` 里：重画一块区域时，盖到这块之外的部分一律不碰。
pub struct Painter<'a> {
    pub(crate) pixels: &'a mut [u8],
    pub(crate) width: i32,
    clip: Rect,
    pub(crate) caches: &'a mut PaintCaches,
}

impl Painter<'_> {
    pub fn clip(&self) -> Rect {
        self.clip
    }

    /// 在现有限制里再收窄到 `rect`。
    pub fn clipped(&mut self, rect: Rect) -> Painter<'_> {
        Painter {
            pixels: self.pixels,
            width: self.width,
            clip: self.clip.intersect(rect),
            caches: self.caches,
        }
    }

    /// 把 `rect` 直接换成 `color`，不和原来的像素混色。半透明的窗口底要这样画：混色的话每重画
    /// 一次就更不透明一点。
    pub fn clear(&mut self, rect: Rect, color: Color) {
        let area = rect.intersect(self.clip);
        let source = color.premultiplied(1.0);
        for y in area.y..area.bottom() {
            let row = y as usize * self.width as usize * 4;
            let span = &mut self.pixels[row + area.x as usize * 4..row + area.right() as usize * 4];
            for pixel in span.as_chunks_mut::<4>().0 {
                *pixel = source;
            }
        }
    }

    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        let area = rect.intersect(self.clip);
        if area.is_empty() || color.a <= 0.0 {
            return;
        }
        let source = color.premultiplied(1.0);
        for y in area.y..area.bottom() {
            self.fill_span(y, area.x, area.right(), source);
        }
    }

    /// 圆角矩形（连续曲率的圆角，见 `corner` 模块）。四个角查覆盖率表，其余整段填。
    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, color: Color) {
        let area = rect.intersect(self.clip);
        if area.is_empty() || color.a <= 0.0 {
            return;
        }
        let width = self.width;
        let pixels = &mut *self.pixels;
        let mask = self
            .caches
            .corners
            .mask_for(&RoundedShape::new(rect, radius, 0.0));
        let size = mask.size;
        let solid = color.premultiplied(1.0);
        let scaled = |coverage: u8| {
            solid.map(|channel| div255(u32::from(channel) * u32::from(coverage)) as u8)
        };
        // 角那几行、几列的范围；奇数宽高时左右（上下）的角会共用中间一列（一行），只画一次。
        let top_end = (rect.y + size).min(rect.bottom());
        let bottom_start = (rect.bottom() - size).max(top_end);
        let left_end = (rect.x + size).min(rect.right());
        let right_start = (rect.right() - size).max(left_end);
        for y in area.y..area.bottom() {
            let mask_row = if y < top_end {
                y - rect.y
            } else if y >= bottom_start {
                rect.bottom() - 1 - y
            } else {
                fill_span(pixels, width, y, area.x, area.right(), solid);
                continue;
            };
            let row = &mask.coverage[(mask_row * size) as usize..((mask_row + 1) * size) as usize];
            for x in area.x..left_end.min(area.right()) {
                let coverage = row[(x - rect.x) as usize];
                if coverage > 0 {
                    blend_at(pixels, width, x, y, scaled(coverage));
                }
            }
            fill_span(
                pixels,
                width,
                y,
                left_end.max(area.x),
                right_start.min(area.right()),
                solid,
            );
            for x in right_start.max(area.x)..area.right() {
                let coverage = row[(rect.right() - 1 - x) as usize];
                if coverage > 0 {
                    blend_at(pixels, width, x, y, scaled(coverage));
                }
            }
        }
    }

    /// 绕中心缩放 `scale` 倍的圆角矩形（按下时的缩放）。边缘落在小数像素上照样抗锯齿，缩放是
    /// 连续的；按整像素收缩只有 0、1、2 像素几档，看起来一跳一跳的。
    pub fn fill_rounded_rect_scaled(&mut self, rect: Rect, radius: f32, scale: f32, color: Color) {
        self.fill_shape(&RoundedShape::scaled(rect, radius, scale), color);
    }

    /// 边缘不在整像素上的形状（缩放中）：每行中间覆盖率只取决于这一行的那段整段填，两头和角上
    /// 的像素逐个算。查不了表：小数位置一变覆盖率就变。
    fn fill_shape(&mut self, shape: &RoundedShape, color: Color) {
        let area = shape.pixel_bounds().intersect(self.clip);
        if area.is_empty() || color.a <= 0.0 {
            return;
        }
        let solid = color.premultiplied(1.0);
        for y in area.y..area.bottom() {
            let (start, end, coverage) = shape.row_interior(y);
            let start = start.clamp(area.x, area.right());
            let end = end.clamp(start, area.right());
            self.blend_shape_pixels(y, area.x, start, color, shape);
            if coverage >= 1.0 {
                self.fill_span(y, start, end, solid);
            } else if coverage > 0.0 {
                self.fill_span(y, start, end, color.premultiplied(coverage));
            }
            self.blend_shape_pixels(y, end, area.right(), color, shape);
        }
    }

    /// 圆角矩形的一圈边：外框覆盖率减去往里收 `width` 的内框覆盖率。每行里内框整段盖满（或外框
    /// 整段盖满、内框没盖到）的那段覆盖率一样，整段算；只有两头和角上的像素逐个算。
    pub fn stroke_rounded_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        let area = rect.intersect(self.clip);
        if area.is_empty() || color.a <= 0.0 {
            return;
        }
        let outer = RoundedShape::new(rect, radius, 0.0);
        let inner = RoundedShape::new(rect, (radius - width).max(0.0), width);
        for y in area.y..area.bottom() {
            let (outer_start, outer_end, outer_row) = outer.row_interior(y);
            let (inner_start, inner_end, inner_row) = inner.row_interior(y);
            // 内框的中段落在外框的中段里面时，这一段的覆盖率只取决于这一行。
            let (start, end) = if inner_end > inner_start {
                (inner_start.max(outer_start), inner_end.min(outer_end))
            } else {
                (outer_start, outer_end)
            };
            let start = start.clamp(area.x, area.right());
            let end = end.clamp(start, area.right());
            let middle = outer_row
                * (1.0
                    - if inner_end > inner_start {
                        inner_row
                    } else {
                        0.0
                    });
            for x in (area.x..start).chain(end..area.right()) {
                let coverage = outer.coverage(x, y) * (1.0 - inner.coverage(x, y));
                if coverage > 0.0 {
                    self.blend_pixel(x, y, color.premultiplied(coverage));
                }
            }
            if middle > 0.0 {
                self.fill_span(y, start, end, color.premultiplied(middle));
            }
        }
    }

    /// 按 8 位覆盖率蒙版画一块颜色（字形）。
    pub fn draw_mask(
        &mut self,
        origin_x: i32,
        origin_y: i32,
        size: (u32, u32),
        mask: &[u8],
        color: Color,
    ) {
        let target = Rect::new(origin_x, origin_y, size.0 as i32, size.1 as i32);
        let area = target.intersect(self.clip);
        if area.is_empty() {
            return;
        }
        let [r, g, b, a] = color.premultiplied(1.0).map(u32::from);
        for y in area.y..area.bottom() {
            let mask_row = (y - origin_y) as usize * size.0 as usize;
            for x in area.x..area.right() {
                let coverage = u32::from(mask[mask_row + (x - origin_x) as usize]);
                if coverage == 0 {
                    continue;
                }
                let scale = |channel: u32| div255(channel * coverage) as u8;
                self.blend_pixel(x, y, [scale(r), scale(g), scale(b), scale(a)]);
            }
        }
    }

    /// 非预乘的 RGBA 位图（彩色表情字形）。
    pub fn draw_rgba(&mut self, origin_x: i32, origin_y: i32, size: (u32, u32), rgba: &[u8]) {
        let target = Rect::new(origin_x, origin_y, size.0 as i32, size.1 as i32);
        let area = target.intersect(self.clip);
        if area.is_empty() {
            return;
        }
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let index =
                    ((y - origin_y) as usize * size.0 as usize + (x - origin_x) as usize) * 4;
                let alpha = u32::from(rgba[index + 3]);
                if alpha == 0 {
                    continue;
                }
                let premultiply = |channel: u8| div255(u32::from(channel) * alpha) as u8;
                self.blend_pixel(
                    x,
                    y,
                    [
                        premultiply(rgba[index]),
                        premultiply(rgba[index + 1]),
                        premultiply(rgba[index + 2]),
                        alpha as u8,
                    ],
                );
            }
        }
    }

    pub(crate) fn blend_pixel(&mut self, x: i32, y: i32, source: [u8; 4]) {
        blend_at(self.pixels, self.width, x, y, source);
    }

    fn fill_span(&mut self, y: i32, start: i32, end: i32, source: [u8; 4]) {
        fill_span(self.pixels, self.width, y, start, end, source);
    }

    fn blend_shape_pixels(
        &mut self,
        y: i32,
        start: i32,
        end: i32,
        color: Color,
        shape: &RoundedShape,
    ) {
        for x in start..end {
            let coverage = shape.coverage(x, y);
            if coverage > 0.0 {
                self.blend_pixel(x, y, color.premultiplied(coverage));
            }
        }
    }
}

fn blend_at(pixels: &mut [u8], width: i32, x: i32, y: i32, source: [u8; 4]) {
    let index = (y as usize * width as usize + x as usize) * 4;
    blend(&mut pixels[index..index + 4], source);
}

fn fill_span(pixels: &mut [u8], width: i32, y: i32, start: i32, end: i32, source: [u8; 4]) {
    if start >= end {
        return;
    }
    let row = y as usize * width as usize * 4;
    let span = &mut pixels[row + start as usize * 4..row + end as usize * 4];
    if source[3] == 255 {
        for pixel in span.as_chunks_mut::<4>().0 {
            *pixel = source;
        }
    } else {
        for pixel in span.as_chunks_mut::<4>().0 {
            blend(pixel, source);
        }
    }
}

fn blend(destination: &mut [u8], source: [u8; 4]) {
    let keep = 255 - u32::from(source[3]);
    for channel in 0..4 {
        destination[channel] =
            (u32::from(source[channel]) + div255(u32::from(destination[channel]) * keep)) as u8;
    }
}

/// `value / 255` 四舍五入，不做除法。
fn div255(value: u32) -> u32 {
    let value = value + 128;
    (value + (value >> 8)) >> 8
}

#[cfg(test)]
mod tests {
    use super::{div255, Canvas};
    use crate::{Color, Rect};

    fn pixel(canvas: &Canvas, x: u32, y: u32) -> [u8; 4] {
        let index = ((y * canvas.width() + x) * 4) as usize;
        canvas.pixels()[index..index + 4].try_into().unwrap()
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
        let mut painter = canvas.painter(clip);
        painter.fill_rect(Rect::new(0, 0, 40, 40), Color::hex(0xffffff));
        painter.fill_rounded_rect(Rect::new(0, 0, 40, 40), 12.0, Color::hex(0xff0000));
        painter.draw_mask(5, 5, (30, 30), &[255; 900], Color::hex(0x00ff00));
        for y in 0..40 {
            for x in 0..40 {
                let inside = clip.contains(f64::from(x) + 0.5, f64::from(y) + 0.5);
                assert_eq!(pixel(&canvas, x, y) != [0; 4], inside, "({x}, {y})");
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
        assert_eq!(pixel(&canvas, 0, 0)[3], 0, "角外");
        assert_eq!(pixel(&canvas, 20, 0)[3], 255, "上边中间");
        assert_eq!(pixel(&canvas, 0, 20)[3], 255, "左边中间");
        let partial = (0..20).any(|y| (1..255).contains(&pixel(&canvas, 0, y)[3]));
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
                        pixel(&canvas, x as u32, y as u32)[3],
                        expected,
                        "{rect:?} r{radius}，({x}, {y})"
                    );
                }
            }
        }
    }

    /// 描边整段算的部分和逐个像素算「外框减内框」一样。
    #[test]
    fn stroke_spans_match_per_pixel_coverage() {
        for (rect, radius, width) in [
            (Rect::new(3, 2, 60, 30), 10.0, 1.0),
            (Rect::new(5, 4, 50, 33), 14.0, 2.0),
            (Rect::new(2, 2, 40, 20), 3.0, 1.5),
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
                        pixel(&canvas, x as u32, y as u32)[3],
                        expected,
                        "{rect:?}，({x}, {y})"
                    );
                }
            }
        }
    }

    /// 整段填的中间和逐个像素算的结果必须一样，整数边缘、小数边缘都是。
    #[test]
    fn interior_spans_match_per_pixel_coverage() {
        for scale in [1.0, 0.973, 0.951] {
            let rect = Rect::new(3, 2, 60, 30);
            let mut fast = Canvas::new(70, 40);
            fast.painter(Rect::new(0, 0, 70, 40))
                .fill_rounded_rect_scaled(rect, 10.0, scale, Color::hex(0xffffff));
            let shape = crate::corner::RoundedShape::scaled(rect, 10.0, scale);
            for y in 0..40 {
                for x in 0..70 {
                    let expected = (shape.coverage(x, y) * 255.0 + 0.5) as u8;
                    assert_eq!(
                        pixel(&fast, x as u32, y as u32)[3],
                        expected,
                        "缩放 {scale}，({x}, {y})"
                    );
                }
            }
        }
    }

    #[test]
    fn shifting_rows_moves_content_and_keeps_outside_untouched() {
        let mut canvas = Canvas::new(4, 6);
        for y in 0..6 {
            let shade = Color::rgba(y as f32 / 10.0, 0.0, 0.0, 1.0);
            canvas
                .painter(canvas_bounds())
                .fill_rect(Rect::new(0, y, 4, 1), shade);
        }
        let before: Vec<[u8; 4]> = (0..6).map(|y| pixel(&canvas, 1, y)).collect();
        canvas.shift_rows(Rect::new(1, 1, 2, 4), -1);
        // 区域内往上挪一行：第 1、2、3 行变成原来的第 2、3、4 行。
        for y in 1..4 {
            assert_eq!(pixel(&canvas, 1, y), before[y as usize + 1]);
        }
        assert_eq!(pixel(&canvas, 0, 1), before[1], "区域外不动");
        assert_eq!(pixel(&canvas, 1, 5), before[5], "区域外不动");

        fn canvas_bounds() -> Rect {
            Rect::new(0, 0, 4, 6)
        }
    }
}

#[cfg(test)]
mod corner_cost {
    use super::Canvas;
    use crate::{Color, Rect};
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
            let mut painter = canvas.painter(Rect::new(0, 0, 800, 600));
            let started = Instant::now();
            for index in 0..count {
                if label.starts_with("按下") {
                    let scale = 0.955 + (index % 10) as f32 * 0.004;
                    painter.fill_rounded_rect_scaled(rect, radius, scale, color);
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
                    .blur_behind(glass, 18.0, 14.0)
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
        let content = Canvas::new(2560, 1440);
        let size = frame.surface_size();
        let mut target = vec![0u8; (size.width * size.height * 4) as usize];
        let started = Instant::now();
        frame.compose_margins(
            Rect::new(0, 0, size.width as i32, size.height as i32),
            &mut target,
            Color::rgba(0.0, 0.0, 0.0, 0.5),
        );
        frame.compose(
            &content,
            content.bounds(),
            &mut target,
            Color::rgba(1.0, 1.0, 1.0, 0.1),
            Color::rgba(0.0, 0.0, 0.0, 0.5),
        );
        println!(
            "外框整面合成          每次 {:7.2} µs",
            started.elapsed().as_secs_f64() * 1e6
        );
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
