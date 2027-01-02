//! 记下要画什么：[`Painter`] 给控件用，[`Painting`] 用完时交给画布那一半（[`Rasterizer`]）画上去。
//! 画布有 CPU 的 [`crate::Canvas`]，别的画法（显卡）在别的 crate 里实现同样的两个 trait。

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use crate::corner::{CornerMask, RoundedShape};
use crate::scene::{Command, RingMasks, Step};
use crate::shadow::CornerShade;
use crate::{Canvas, Color, Rect, Shift};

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

/// 记下的各步和记的时候要查的缓存，每块画布一份：步骤画完清空，留着容量下次接着用；缓存跨帧留着。
#[derive(Default)]
pub struct Recorder {
    steps: Vec<Step>,
    caches: PaintCaches,
}

/// 画布里把记下的几步画上去的那一半：CPU 画布的像素，或者显卡上的纹理。
pub trait Rasterizer {
    /// 把 `steps` 画进 `regions`（互不重叠的几块；每一步只画在它自己的裁剪框里）。只准读写这几块：窗口的画布上，别处的
    /// 边上还盖着外框。
    fn rasterize(&mut self, steps: &[Step], regions: &[Rect]);
}

/// 能画上去的画布：运行时按这个画，不管是哪种。
pub trait PaintTarget {
    fn bounds(&self) -> Rect;

    /// 里面还没有画过东西（刚建、换了大小、换了画法）：要整面画。开始画（[`Self::painting`]）以后就不是了。
    fn fresh(&self) -> bool;

    /// 这一帧变了的以外还缺哪几块：几张图轮着画时，手上这张上次画过以后变过的。有东西要画时一起补上，没有就不
    /// 为它们画一帧。
    fn missing(&self) -> &[Rect];

    /// `area` 里的内容整体挪了 `shift`（滚动），返回还要重画哪一块：挪得动像素的画布只剩新露出的一条，重画比挪便宜的
    /// （显卡）是整个 `area`。
    fn shift_pixels(&mut self, area: Rect, shift: Shift) -> Rect;

    /// 一帧里画好几块（[`Painting::region`]），用完时一起画上去。
    fn painting(&mut self) -> Painting<'_>;
}

/// 一次重画的画笔：先记下要画的，用完（离开作用域）时一起交给画布画上去。
pub struct Painting<'a> {
    painter: Painter<'a>,
    rasterizer: &'a mut dyn Rasterizer,
    bounds: Rect,
    /// 这次要画的几块（互不重叠）。
    regions: Vec<Rect>,
}

impl<'a> Painting<'a> {
    /// 记在 `recorder` 里，用完时交给 `rasterizer` 画到 `bounds` 那么大的画布上（画布实现
    /// [`PaintTarget::painting`] 时用）。
    pub fn new(
        recorder: &'a mut Recorder,
        rasterizer: &'a mut dyn Rasterizer,
        bounds: Rect,
    ) -> Self {
        Self {
            painter: Painter {
                steps: &mut recorder.steps,
                clip: Rect::default(),
                caches: &mut recorder.caches,
            },
            rasterizer,
            bounds,
            regions: Vec::new(),
        }
    }

    /// 只画 `clip` 这一块，画笔本身就画在这一块里（[`Canvas::painter`]）。
    pub(crate) fn only(mut self, clip: Rect) -> Self {
        let clip = clip.intersect(self.bounds);
        self.painter.clip = clip;
        self.regions.push(clip);
        self
    }

    /// 再画一块 `clip`（和已经要画的不重叠）：返回只画在这一块里的画笔。一帧里变了的几块用同一个
    /// [`PaintTarget::painting`] 画，几块的活一起算要不要叫别的线程帮忙。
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
        self.rasterizer.rasterize(self.painter.steps, &self.regions);
        self.painter.steps.clear();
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
                    rounded: None,
                },
            );
        }
    }

    /// `paint` 画的东西只露出 `rect` 带 `radius` 圆角的里面（带底色的圆角容器上再画一遍悬停底）。只有碰到四个角的
    /// 才先画进一层透明的底、再按角的覆盖率混上来（和带圆角的图片一样）；碰不到的直接画，按矩形裁就是按圆角裁。
    pub fn rounded(&mut self, rect: Rect, radius: f32, paint: impl FnOnce(&mut Painter)) {
        let clip = self.clip.intersect(rect);
        if clip.is_empty() {
            return;
        }
        let mut steps = Vec::new();
        paint(&mut Painter {
            steps: &mut steps,
            clip,
            caches: self.caches,
        });
        let shape = RoundedShape::new(rect, radius, 0.0);
        let mask = self.caches.corners.mask_for(&shape);
        let size = mask.size;
        let corners = [
            Rect::new(rect.x, rect.y, size, size),
            Rect::new(rect.right() - size, rect.y, size, size),
            Rect::new(rect.x, rect.bottom() - size, size, size),
            Rect::new(rect.right() - size, rect.bottom() - size, size, size),
        ];
        let area = steps
            .iter()
            .fold(Rect::default(), |area, step| area.union(step.reach));
        if !corners.iter().any(|corner| corner.intersects(area)) {
            self.steps.append(&mut steps);
            return;
        }
        self.record(
            area,
            Command::Group {
                area,
                opacity: 1.0,
                steps,
                rounded: Some((shape, mask)),
            },
        );
    }

    /// 记下一步；碰不到裁剪框的（`reach` 是它会画到的范围）不记。
    pub(crate) fn record(&mut self, reach: Rect, command: Command) {
        let reach = reach.intersect(self.clip);
        if !reach.is_empty() {
            self.steps.push(Step {
                clip: self.clip,
                reach,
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
        let shape = RoundedShape::new(rect, radius, 0.0);
        let mask = self.caches.corners.mask_for(&shape);
        self.record(
            rect,
            Command::RoundedRect {
                rect,
                shape,
                mask,
                color,
            },
        );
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

    /// 边落在小数像素上的圆角矩形（拉长、压扁了的圆钮和选中块）：`edges` 是左、上、右、下。停在整像素上时（动画
    /// 走完了）和 [`Self::fill_rounded_rect`] 一样查表，不逐像素算。
    pub fn fill_rounded_edges(&mut self, edges: [f32; 4], radius: f32, color: Color) {
        if let Some(rect) = whole_pixels(edges) {
            self.fill_rounded_rect(rect, radius, color);
            return;
        }
        let [left, top, right, bottom] = edges;
        self.fill_shape(
            RoundedShape::from_edges(left, top, right, bottom, radius),
            color,
        );
    }

    /// 圆角矩形（边可以落在小数像素上，`edges` 是左、上、右、下）里面直接换成 `color`，不和原来的像素混：半透明的底
    /// 上再放一块圆角的、更透的底，或者几块同色的叠在一起不越叠越实。
    pub fn replace_rounded_edges(&mut self, edges: [f32; 4], radius: f32, color: Color) {
        self.replace_partly(edges, radius, color, 1.0);
    }

    fn replace_partly(&mut self, edges: [f32; 4], radius: f32, color: Color, strength: f32) {
        let [left, top, right, bottom] = edges;
        let shape = RoundedShape::from_edges(left, top, right, bottom, radius);
        let mask = whole_pixels(edges).map(|rect| (rect, self.caches.corners.mask_for(&shape)));
        self.record(
            shape.pixel_bounds(),
            Command::Replace {
                shape,
                mask,
                color,
                strength,
            },
        );
    }

    /// 同 [`Self::replace_rounded_edges`]，整像素对齐的。
    pub fn replace_rounded_rect(&mut self, rect: Rect, radius: f32, color: Color) {
        self.replace_rounded_rect_partly(rect, radius, color, 1.0);
    }

    /// 同 [`Self::replace_rounded_rect`]，只换到 `strength`（0..=1），剩下几成还是原来的（正淡入淡出的一块）。先把
    /// `color` 淡下去再换不行：底下的花样一开始就整个没了，淡完那一下又整个跳出来。
    pub fn replace_rounded_rect_partly(
        &mut self,
        rect: Rect,
        radius: f32,
        color: Color,
        strength: f32,
    ) {
        let edges = [rect.x, rect.y, rect.right(), rect.bottom()].map(|edge| edge as f32);
        self.replace_partly(edges, radius, color, strength);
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
        // 整像素宽的边内框也落在整像素上，两框的角都能查表。
        let masks = (width >= 1.0 && width.fract() == 0.0).then(|| {
            Box::new(RingMasks {
                outer: (rect, self.caches.corners.mask_for(&outer)),
                inner: (
                    rect.inset(width as i32),
                    self.caches.corners.mask_for(&inner),
                ),
            })
        });
        self.stroke_shape(outer, inner, color, masks);
    }

    /// 边落在小数像素上的圆角矩形往里 `width` 宽的一圈（会动的、包着控件的那一圈）：`edges` 是左、上、右、下。
    pub fn stroke_rounded_edges(&mut self, edges: [f32; 4], radius: f32, width: f32, color: Color) {
        if let Some(rect) = whole_pixels(edges) {
            self.stroke_rounded_rect(rect, radius, width, color);
            return;
        }
        let [left, top, right, bottom] = edges;
        let outer = RoundedShape::from_edges(left, top, right, bottom, radius);
        let inner = outer.inset(width, (radius - width).max(0.0));
        self.stroke_shape(outer, inner, color, None);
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
        // 没在缩放（按钮静止时）就是整像素对齐的，走查表的那条路。
        if scale == 1.0 {
            self.stroke_rounded_rect(rect, radius, width, color);
            return;
        }
        let outer = RoundedShape::scaled(rect, radius, (scale, scale));
        let inner = outer.inset(width, (radius * scale - width).max(0.0));
        self.stroke_shape(outer, inner, color, None);
    }

    fn stroke_shape(
        &mut self,
        outer: RoundedShape,
        inner: RoundedShape,
        color: Color,
        masks: Option<Box<RingMasks>>,
    ) {
        if color.a > 0.0 {
            self.record(
                outer.pixel_bounds(),
                Command::Stroke {
                    outer,
                    inner,
                    color,
                    masks,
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
        self.draw_cached_turned(key, frame, 0.0, color, render);
    }

    /// 同 [`Self::draw_cached`]，图案绕 `frame` 的中心顺时针转 `turn`（弧度）再盖：存的还是没转的那张，
    /// 盖的时候才转，一直在转的图标不用每个角度存一张、重画一遍。
    pub fn draw_cached_turned(
        &mut self,
        key: u64,
        frame: Rect,
        turn: f32,
        color: Color,
        render: impl FnOnce(&mut Painter, Rect),
    ) {
        let reach = if turn == 0.0 {
            frame
        } else {
            frame.turned(turn)
        };
        if frame.is_empty() || !reach.intersects(self.clip) {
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
        self.record(
            reach,
            Command::Mask {
                frame,
                key,
                mask,
                color,
                turn,
            },
        );
    }
}

/// 左、上、右、下四条边都落在整像素上（差不到千分之一像素）时，就是这个矩形。
fn whole_pixels(edges: [f32; 4]) -> Option<Rect> {
    let rounded = edges.map(f32::round);
    let whole = edges
        .iter()
        .zip(rounded)
        .all(|(edge, round)| (edge - round).abs() < 1.0e-3);
    let [left, top, right, bottom] = rounded.map(|edge| edge as i32);
    whole.then(|| Rect::from_edges(left, top, right, bottom))
}
