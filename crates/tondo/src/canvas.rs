use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use crate::corner::{CornerMask, RoundedShape};
use crate::scene::{self, Command, Step};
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
    shadow_corners: HashMap<(u32, u32), Arc<CornerShade>>,
    /// 画好存起来的单色小图案（图标）的覆盖率，按调用方给的键。
    masks: HashMap<u64, Arc<[u8]>>,
    /// 模糊用的两块来回倒的缓冲区。
    pub(crate) blur: (Vec<u8>, Vec<u8>),
}

/// 算好的角的覆盖率表。连续曲率的角每个像素要算好几次幂函数，比圆弧贵几倍；同一种角在哪个
/// 矩形上都一样，所以算一次存起来，以后查表。
#[derive(Default)]
pub(crate) struct CornerMasks {
    masks: HashMap<(u32, u32), Arc<CornerMask>>,
}

impl PaintCaches {
    pub(crate) fn shadow_corner(&mut self, corner: f32, sigma: f32) -> Arc<CornerShade> {
        let key = (corner.to_bits(), sigma.to_bits());
        if self.shadow_corners.len() >= MAX_CORNER_MASKS && !self.shadow_corners.contains_key(&key)
        {
            self.shadow_corners.clear();
        }
        Arc::clone(
            self.shadow_corners
                .entry(key)
                .or_insert_with(|| Arc::new(CornerShade::new(corner, sigma))),
        )
    }
}

impl CornerMasks {
    pub(crate) fn mask_for(&mut self, shape: &RoundedShape) -> Arc<CornerMask> {
        if self.masks.len() >= MAX_CORNER_MASKS && !self.masks.contains_key(&shape.corner_key()) {
            self.masks.clear();
        }
        Arc::clone(
            self.masks
                .entry(shape.corner_key())
                .or_insert_with(|| Arc::new(shape.corner_mask())),
        )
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
    /// 一次重画记下的各步，画完清空，留着容量下次接着用。
    steps: Vec<Step>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
            caches: PaintCaches::default(),
            steps: Vec::new(),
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

    /// 在 `clip` 里画：返回的画笔用完时画上去（见 [`Painting`]）。
    pub fn painter(&mut self, clip: Rect) -> Painting<'_> {
        let region = clip.intersect(self.bounds());
        let mut painting = self.painting();
        painting.painter.clip = region;
        painting.regions.push(region);
        painting
    }

    /// 一帧里画好几块（[`Painting::region`]），用完时一起画上去。
    pub fn painting(&mut self) -> Painting<'_> {
        let bounds = self.bounds();
        Painting {
            painter: Painter {
                steps: &mut self.steps,
                clip: Rect::default(),
                caches: &mut self.caches,
            },
            pixels: &mut self.pixels,
            width: self.width as i32,
            bounds,
            regions: Vec::new(),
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

/// [`Canvas::painter`] 给的画笔：先记下要画的，用完（离开作用域）时一起画到画布上，要画的区域
/// 大时分给几个线程（见 [`crate::scene`]）。
pub struct Painting<'a> {
    painter: Painter<'a>,
    pixels: &'a mut [u8],
    width: i32,
    bounds: Rect,
    /// 这次要画的几块（互不重叠）。
    regions: Vec<Rect>,
}

impl Painting<'_> {
    /// 再画一块 `clip`（和已经要画的不重叠）：返回只画在这一块里的画笔。一帧里变了的几块用同一个
    /// [`Canvas::painting`] 画，几块的活一起算要不要叫别的线程帮忙。
    pub fn region(&mut self, clip: Rect) -> Painter<'_> {
        let clip = clip.intersect(self.bounds);
        self.regions.push(clip);
        Painter {
            steps: self.painter.steps,
            clip,
            caches: self.painter.caches,
        }
    }
}

impl<'a> Deref for Painting<'a> {
    type Target = Painter<'a>;

    fn deref(&self) -> &Painter<'a> {
        &self.painter
    }
}

impl<'a> DerefMut for Painting<'a> {
    fn deref_mut(&mut self) -> &mut Painter<'a> {
        &mut self.painter
    }
}

impl Drop for Painting<'_> {
    fn drop(&mut self) {
        let painter = &mut self.painter;
        scene::rasterize(
            painter.steps,
            self.pixels,
            self.width,
            &self.regions,
            &mut painter.caches.blur,
        );
        painter.steps.clear();
    }
}

/// 在画布上画东西，所有绘制都被限制在 `clip` 里：重画一块区域时，盖到这块之外的部分一律不碰。
/// 画的时候只记下来（查好角的覆盖率表、字形这些要用缓存的），像素在 [`Painting`] 用完时才动。
pub struct Painter<'a> {
    steps: &'a mut Vec<Step>,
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
            steps: self.steps,
            clip: self.clip.intersect(rect),
            caches: self.caches,
        }
    }

    /// `paint` 画的东西整块按 `opacity`（0..=1）淡下去盖上，只画在 `bounds` 里：先画进一块透明的底
    /// 再整块混上来，叠在一起的部分不会互相透出来（淡入淡出的条目）。
    pub fn faded(&mut self, bounds: Rect, opacity: f32, paint: impl FnOnce(&mut Painter)) {
        let area = self.clip.intersect(bounds);
        if area.is_empty() || opacity <= 0.0 {
            return;
        }
        if opacity >= 1.0 {
            return paint(&mut self.clipped(area));
        }
        let mut steps = Vec::new();
        paint(&mut Painter {
            steps: &mut steps,
            clip: area,
            caches: self.caches,
        });
        if !steps.is_empty() {
            self.record(
                area,
                Command::Group {
                    area,
                    opacity,
                    steps,
                },
            );
        }
    }

    /// 记下一步；碰不到裁剪框的（`reach` 是它会画到的范围）不记。
    pub(crate) fn record(&mut self, reach: Rect, command: Command) {
        if reach.intersects(self.clip) {
            self.steps.push(Step {
                clip: self.clip,
                command,
            });
        }
    }

    /// 把 `rect` 直接换成 `color`，不和原来的像素混色。半透明的窗口底要这样画：混色的话每重画
    /// 一次就更不透明一点。
    pub fn clear(&mut self, rect: Rect, color: Color) {
        self.record(rect, Command::Clear { rect, color });
    }

    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        if color.a > 0.0 {
            self.record(rect, Command::FillRect { rect, color });
        }
    }

    /// 圆角矩形（连续曲率的圆角，见 `corner` 模块）。四个角查覆盖率表，其余整段填。
    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, color: Color) {
        if color.a <= 0.0 || !rect.intersects(self.clip) {
            return;
        }
        let mask = self
            .caches
            .corners
            .mask_for(&RoundedShape::new(rect, radius, 0.0));
        self.record(rect, Command::RoundedRect { rect, mask, color });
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
        self.fill_shape(RoundedShape::scaled(rect, radius, scale), color);
    }

    /// 边落在小数像素上的圆角矩形（拉长、压扁了的圆钮和选中块）：`edges` 是左、上、右、下。
    pub fn fill_rounded_edges(&mut self, edges: [f32; 4], radius: f32, color: Color) {
        let [left, top, right, bottom] = edges;
        self.fill_shape(
            RoundedShape::from_edges(left, top, right, bottom, radius),
            color,
        );
    }

    fn fill_shape(&mut self, shape: RoundedShape, color: Color) {
        if color.a > 0.0 {
            self.record(shape.pixel_bounds(), Command::Shape { shape, color });
        }
    }

    /// 圆角矩形的一圈边。
    pub fn stroke_rounded_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        let outer = RoundedShape::new(rect, radius, 0.0);
        let inner = outer.inset(width, (radius - width).max(0.0));
        self.stroke_shape(outer, inner, color);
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
        self.stroke_shape(outer, inner, color);
    }

    fn stroke_shape(&mut self, outer: RoundedShape, inner: RoundedShape, color: Color) {
        if color.a > 0.0 {
            self.record(
                outer.pixel_bounds(),
                Command::Stroke {
                    outer,
                    inner,
                    color,
                },
            );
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
            Some(mask) => Arc::clone(mask),
            None => {
                let mut scratch = Canvas::new(frame.width as u32, frame.height as u32);
                let local = Rect::new(0, 0, frame.width, frame.height);
                render(&mut scratch.painter(local), local);
                let mask: Arc<[u8]> = scratch
                    .pixels()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| pixel[3])
                    .collect();
                self.caches.masks.insert(key, Arc::clone(&mask));
                mask
            }
        };
        self.record(frame, Command::Mask { frame, mask, color });
    }
}

#[cfg(test)]
#[path = "canvas_tests.rs"]
mod tests;
