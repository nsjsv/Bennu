use std::collections::HashMap;
use std::rc::Rc;

use crate::corner::{CornerMask, RoundedShape};
use crate::shadow::CornerShade;
use crate::{Color, Rect};

/// 界面上用到的圆角就那么几种；超过这么多种（缩放倍数反复变）就清空重来，不让表无限长。
const MAX_CORNER_MASKS: usize = 64;
/// 存起来的图案超过这么多种就清空重来。
const MAX_MASKS: usize = 256;

/// 跨帧留着的东西：省掉重复计算和每帧的大块分配。
#[derive(Default)]
pub(crate) struct PaintCaches {
    pub(crate) corners: CornerMasks,
    /// 大阴影四个角的浓度表，按（圆角、σ）。
    shadow_corners: HashMap<(u32, u32), Rc<CornerShade>>,
    /// 画好存起来的单色小图案（图标）的覆盖率，按调用方给的键。
    masks: HashMap<u64, Rc<[u8]>>,
    /// 模糊用的两块来回倒的缓冲区。
    pub(crate) blur: (Vec<u8>, Vec<u8>),
}

/// 算好的角的覆盖率表。连续曲率的角每个像素要算好几次幂函数，比圆弧贵几倍；同一种角在哪个
/// 矩形上都一样，所以算一次存起来，以后查表。
#[derive(Default)]
pub(crate) struct CornerMasks {
    masks: HashMap<(u32, u32), CornerMask>,
}

impl PaintCaches {
    pub(crate) fn shadow_corner(&mut self, corner: f32, sigma: f32) -> Rc<CornerShade> {
        let key = (corner.to_bits(), sigma.to_bits());
        if self.shadow_corners.len() >= MAX_CORNER_MASKS && !self.shadow_corners.contains_key(&key)
        {
            self.shadow_corners.clear();
        }
        Rc::clone(
            self.shadow_corners
                .entry(key)
                .or_insert_with(|| Rc::new(CornerShade::new(corner, sigma))),
        )
    }
}

impl CornerMasks {
    pub(crate) fn mask_for(&mut self, shape: &RoundedShape) -> &CornerMask {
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

    /// `area`（在画布里）的像素，一行接一行：预乘的 RGBA。
    pub fn region(&self, area: Rect) -> Vec<u8> {
        let area = area.intersect(self.bounds());
        let stride = self.width as usize * 4;
        let mut region = Vec::with_capacity(area.area() as usize * 4);
        for y in area.y..area.bottom() {
            let start = y as usize * stride + area.x as usize * 4;
            region.extend_from_slice(&self.pixels[start..start + area.width as usize * 4]);
        }
        region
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

    /// 绕中心横向、纵向各缩放 `scale` 倍的圆角矩形（按下时压扁、松手弹回）。边缘落在小数像素上
    /// 照样抗锯齿，缩放是连续的；按整像素收缩只有 0、1、2 像素几档，看起来一跳一跳的。
    pub fn fill_rounded_rect_scaled(
        &mut self,
        rect: Rect,
        radius: f32,
        scale: (f32, f32),
        color: Color,
    ) {
        self.fill_shape(&RoundedShape::scaled(rect, radius, scale), color);
    }

    /// 边落在小数像素上的圆角矩形（拉长、压扁了的圆钮和选中块）：`edges` 是左、上、右、下。
    pub fn fill_rounded_edges(&mut self, edges: [f32; 4], radius: f32, color: Color) {
        let [left, top, right, bottom] = edges;
        self.fill_shape(
            &RoundedShape::from_edges(left, top, right, bottom, radius),
            color,
        );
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

    /// 圆角矩形的一圈边。
    pub fn stroke_rounded_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        let outer = RoundedShape::new(rect, radius, 0.0);
        let inner = outer.inset(width, (radius - width).max(0.0));
        self.stroke_shape(&outer, &inner, color);
    }

    /// 绕中心缩放 `scale` 倍的圆角矩形的一圈边（按下的勾选框），边宽不变。边缘落在小数像素上，
    /// 缩放是连续的。
    pub fn stroke_rounded_rect_scaled(
        &mut self,
        rect: Rect,
        radius: f32,
        scale: f32,
        width: f32,
        color: Color,
    ) {
        let outer = RoundedShape::scaled(rect, radius, (scale, scale));
        let inner = outer.inset(width, (radius * scale - width).max(0.0));
        self.stroke_shape(&outer, &inner, color);
    }

    /// 外框覆盖率减去内框覆盖率。每行里内框整段盖满（或外框整段盖满、内框没盖到）的那段覆盖率
    /// 一样，整段算；只有两头和角上的像素逐个算。
    fn stroke_shape(&mut self, outer: &RoundedShape, inner: &RoundedShape, color: Color) {
        let area = outer.pixel_bounds().intersect(self.clip);
        if area.is_empty() || color.a <= 0.0 {
            return;
        }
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

    /// 画一个单色的小图案（图标）：头一次让 `render` 用白色画进一张和 `frame` 一样大的空白画布、
    /// 留下覆盖率存起来，之后直接按 `color` 盖上去。线条图标每次重算抗锯齿的线要几十微秒，查表
    /// 只是盖一块颜色。`key` 要把图案和大小都分开。
    pub fn draw_cached(
        &mut self,
        key: u64,
        frame: Rect,
        color: Color,
        render: impl FnOnce(&mut Painter, Rect),
    ) {
        if frame.is_empty() || !frame.intersects(self.clip) {
            return;
        }
        if self.caches.masks.len() >= MAX_MASKS && !self.caches.masks.contains_key(&key) {
            self.caches.masks.clear();
        }
        let mask = match self.caches.masks.get(&key) {
            Some(mask) => Rc::clone(mask),
            None => {
                let mut scratch = Canvas::new(frame.width as u32, frame.height as u32);
                let local = Rect::new(0, 0, frame.width, frame.height);
                render(&mut scratch.painter(local), local);
                let mask: Rc<[u8]> = scratch
                    .pixels()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| pixel[3])
                    .collect();
                self.caches.masks.insert(key, Rc::clone(&mask));
                mask
            }
        };
        self.draw_mask(
            frame.x,
            frame.y,
            (frame.width as u32, frame.height as u32),
            &mask,
            color,
        );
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

    /// 一行里 `[start, end)` 盖上同一个预乘颜色。
    pub(crate) fn blend_span(&mut self, y: i32, start: i32, end: i32, source: [u8; 4]) {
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

pub(crate) fn blend_at(pixels: &mut [u8], width: i32, x: i32, y: i32, source: [u8; 4]) {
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
    let below = u32::from_le_bytes(destination.try_into().expect("一个像素四个字节"));
    let blended = u32::from_le_bytes(source) + scale_channels(below, keep);
    destination.copy_from_slice(&blended.to_le_bytes());
}

/// 四个通道各乘 `keep / 255`（四舍五入，和 [`div255`] 逐个算的结果一样）。两个通道一组塞进一个
/// u32 一起乘：每组 16 位放得下 255 × 255 + 128，半透明的大块（悬停的淡底）快好几倍。
fn scale_channels(pixel: u32, keep: u32) -> u32 {
    let low = (pixel & 0x00ff_00ff) * keep + 0x0080_0080;
    let low = ((low + ((low >> 8) & 0x00ff_00ff)) >> 8) & 0x00ff_00ff;
    let high = ((pixel >> 8) & 0x00ff_00ff) * keep + 0x0080_0080;
    let high = (high + ((high >> 8) & 0x00ff_00ff)) & 0xff00_ff00;
    low | high
}

/// `value / 255` 四舍五入，不做除法。
fn div255(value: u32) -> u32 {
    let value = value + 128;
    (value + (value >> 8)) >> 8
}

#[cfg(test)]
#[path = "canvas_tests.rs"]
mod tests;
