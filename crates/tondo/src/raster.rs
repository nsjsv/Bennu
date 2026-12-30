//! 真正改像素的那一层：画布上连续的几整行（整块或分给一个线程的一条），每一步只碰这几行和这一步
//! 自己的裁剪框的交。各种形状的逐像素算法都在这里（和别的模块里的 `impl Raster`）。

use std::cell::Cell;
use std::sync::Arc;

use crate::corner::{CornerMask, RoundedShape};
use crate::scene::{RingMasks, Step};
use crate::{Color, Rect};

thread_local! {
    /// 淡入淡出的一组先画进去的透明底，每个画的线程留一块接着用（最大是一条的宽乘 32 行）。
    static GROUP_BUFFER: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
}

pub(crate) struct Raster<'a> {
    /// 一行 `stride` 个像素，第一个像素在画布上的 `origin`。
    pixels: &'a mut [u8],
    stride: i32,
    origin: (i32, i32),
    /// 这些像素占的范围（再和整次重画的区域交过）。
    rows: Rect,
    /// 当前这一步能画的地方：`rows` 和这一步的裁剪框的交。
    pub(crate) clip: Rect,
    /// 混上去之前先按它（0..=255）淡下去，255 是不淡：淡下去的一组里和谁都不叠的那一步直接画在这里，和先
    /// 画进一层透明的底、再整块按它混上来一个像素都不差（透明的底上画一步得到的就是它本来要混的颜色）。
    fade: u32,
}

impl<'a> Raster<'a> {
    pub(crate) fn new(pixels: &'a mut [u8], stride: i32, origin: (i32, i32), rows: Rect) -> Self {
        Self {
            pixels,
            stride,
            origin,
            rows,
            clip: rows,
            fade: 255,
        }
    }

    /// 换到下一步：只能画在 `clip` 和这几行的交里。
    pub(crate) fn restrict(&mut self, clip: Rect) {
        self.clip = self.rows.intersect(clip);
    }

    fn index(&self, x: i32, y: i32) -> usize {
        let (left, top) = self.origin;
        ((y - top) as usize * self.stride as usize + (x - left) as usize) * 4
    }

    /// 一组（`steps`）按 `opacity` 淡下去混上来，组里叠着的东西（格子的底和上面的字）不会互相透出来。
    ///
    /// 只有画到的地方叠在一起的几步要先画进一块透明的底、再整块混上来；和谁都不叠的一步直接画，混之前
    /// 按浓度淡下去（[`Self::fade`]），一个像素都不差。整组一块底的话，底多大就要清多大、混多大：列表里
    /// 一行的字和图标稀稀拉拉，大半是空的（8K 下一行一百多万像素），列表↔网格时几十行一起淡出。
    pub(crate) fn draw_group(
        &mut self,
        area: Rect,
        opacity: f32,
        steps: &[Step],
        rounded: Option<&(RoundedShape, Arc<CornerMask>)>,
    ) {
        let shown = area.intersect(self.clip);
        let alpha = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        if shown.is_empty() || alpha == 0 {
            return;
        }
        if let Some((shape, mask)) = rounded {
            return self.draw_rounded(shown, alpha, steps, shape.pixel_bounds(), mask);
        }
        let bounds: Vec<Rect> = steps
            .iter()
            .map(|step| step.drawn_bounds().intersect(shown))
            .collect();
        let mut pieces = overlapping(&bounds);
        pieces.sort_unstable();
        for piece in pieces.chunk_by(|a, b| a.0 == b.0) {
            match piece {
                [(_, only)] if steps[*only].fades_in_place() => {
                    self.fade = alpha;
                    steps[*only].paint(self);
                    self.fade = 255;
                }
                _ => {
                    let reach = piece.iter().fold(Rect::default(), |reach, (_, index)| {
                        reach.union(bounds[*index])
                    });
                    let piece = piece.iter().map(|(_, index)| &steps[*index]);
                    self.layer(reach, alpha, piece, None);
                }
            }
        }
    }

    /// 只露出圆角矩形（占 `frame`，角的覆盖率表 `mask`）里面的一组：四个角那几块先画进一层、按覆盖率混上来；
    /// 别处不淡时直接画（画进透明的底再原样混上来和直接画一样），淡的话也先画进一层。一层只有角那么大：悬停底
    /// 碰到卡片的角时整行那么宽，8K 下几十万像素。切法和查覆盖率一样（[`corner_cover`]）：小圆的角挨着时不重。
    fn draw_rounded(
        &mut self,
        shown: Rect,
        alpha: u32,
        steps: &[Step],
        frame: Rect,
        mask: &CornerMask,
    ) {
        let size = mask.size;
        let columns = {
            let left = (frame.x + size).min(frame.right());
            let right = (frame.right() - size).max(left);
            [(frame.x, left), (left, right), (right, frame.right())]
        };
        let rows = {
            let top = (frame.y + size).min(frame.bottom());
            let bottom = (frame.bottom() - size).max(top);
            [(frame.y, top), (top, bottom), (bottom, frame.bottom())]
        };
        for (row, (top, bottom)) in rows.into_iter().enumerate() {
            for (column, (left, right)) in columns.into_iter().enumerate() {
                let piece = Rect::from_edges(left, top, right, bottom).intersect(shown);
                if piece.is_empty() {
                    continue;
                }
                let corner = row != 1 && column != 1;
                if corner {
                    self.layer(piece, alpha, steps.iter(), Some((frame, mask)));
                } else if alpha == 255 {
                    let whole = self.rows;
                    self.rows = whole.intersect(piece);
                    for step in steps {
                        step.paint(self);
                    }
                    self.rows = whole;
                } else {
                    self.layer(piece, alpha, steps.iter(), None);
                }
            }
        }
    }

    /// `steps` 先画进 `area` 那么大一块透明的底，再整块按 `alpha`（0..=255）混上来；有 `corners` 时（圆角矩形
    /// 占的那块和它角的覆盖率表）角上的像素再按覆盖率淡掉。
    fn layer<'s>(
        &mut self,
        area: Rect,
        alpha: u32,
        steps: impl Iterator<Item = &'s Step>,
        corners: Option<(Rect, &CornerMask)>,
    ) {
        // 组里套组的拿到的是空的，自己另分配。
        let mut buffer = GROUP_BUFFER.take();
        buffer.clear();
        buffer.resize(area.area() as usize * 4, 0);
        let mut inner = Raster::new(&mut buffer, area.width, (area.x, area.y), area);
        for step in steps {
            step.paint(&mut inner);
        }
        let row_bytes = area.width as usize * 4;
        for (row, y) in buffer.chunks_exact(row_bytes).zip(area.y..area.bottom()) {
            let span = self.span_mut(y, area.x, area.right());
            for ((target, source), x) in span
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(row.as_chunks::<4>().0)
                .zip(area.x..)
            {
                let source = u32::from_le_bytes(*source);
                let alpha = corners.map_or(alpha, |(frame, mask)| {
                    (alpha * corner_cover(frame, mask, x, y) + 127) / 255
                });
                if source != 0 {
                    blend(target, scale_channels(source, alpha).to_le_bytes());
                }
            }
        }
        GROUP_BUFFER.set(buffer);
    }

    /// 第 `y` 行 `[start, end)` 那段像素。
    pub(crate) fn span_mut(&mut self, y: i32, start: i32, end: i32) -> &mut [u8] {
        let from = self.index(start, y);
        &mut self.pixels[from..from + (end - start) as usize * 4]
    }

    pub(crate) fn blend_pixel(&mut self, x: i32, y: i32, source: [u8; 4]) {
        let source = self.faded(source);
        let index = self.index(x, y);
        blend(&mut self.pixels[index..index + 4], source);
    }

    /// 不透明的直接拷过去（不用混）只在不淡的时候行。
    pub(crate) fn copies_opaque(&self) -> bool {
        self.fade == 255
    }

    /// 预乘过的颜色按 [`Self::fade`] 淡下去。
    fn faded(&self, source: [u8; 4]) -> [u8; 4] {
        match self.fade {
            255 => source,
            fade => scale_channels(u32::from_le_bytes(source), fade).to_le_bytes(),
        }
    }

    /// 一行里 `[start, end)` 盖上同一个预乘颜色。
    pub(crate) fn fill_span(&mut self, y: i32, start: i32, end: i32, source: [u8; 4]) {
        if start >= end {
            return;
        }
        let source = self.faded(source);
        let span = self.span_mut(y, start, end);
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

    pub(crate) fn clear(&mut self, rect: Rect, color: Color) {
        let area = rect.intersect(self.clip);
        let source = color.premultiplied(1.0);
        for y in area.y..area.bottom() {
            self.replace_span(y, area.x, area.right(), source, 255);
        }
    }

    /// 一行里 `[start, end)` 从原来的像素朝同一个预乘颜色 `source` 走 `level`（0..=255）：满的就是换成它。
    fn replace_span(&mut self, y: i32, start: i32, end: i32, source: [u8; 4], level: u32) {
        if start >= end {
            return;
        }
        let pixels = self.span_mut(y, start, end).as_chunks_mut::<4>().0;
        if level == 255 {
            pixels.fill(source);
            return;
        }
        let toward = scale_channels(u32::from_le_bytes(source), level);
        for pixel in pixels {
            let kept = scale_channels(u32::from_le_bytes(*pixel), 255 - level);
            *pixel = (kept + toward).to_le_bytes();
        }
    }

    pub(crate) fn fill_rect(&mut self, rect: Rect, color: Color) {
        let area = rect.intersect(self.clip);
        let source = color.premultiplied(1.0);
        for y in area.y..area.bottom() {
            self.fill_span(y, area.x, area.right(), source);
        }
    }

    /// 整像素对齐的圆角矩形，四个角查 `mask`（这种角的覆盖率表），其余整段填。
    pub(crate) fn fill_rounded_rect(&mut self, rect: Rect, mask: &CornerMask, color: Color) {
        let solid = color.premultiplied(1.0);
        self.masked_rows(
            rect,
            mask,
            |raster, y, start, end| raster.fill_span(y, start, end, solid),
            |raster, x, y, coverage| {
                let scaled =
                    solid.map(|channel| div255(u32::from(channel) * u32::from(coverage)) as u8);
                raster.blend_pixel(x, y, scaled);
            },
        );
    }

    /// 同 [`Self::fill_rounded_rect`]，盖到的像素从原来的换成 `color`（换到 `strength` 那几成），不和原来的混；角上按
    /// 覆盖率再少换一些。
    pub(crate) fn replace_rounded_rect(
        &mut self,
        rect: Rect,
        mask: &CornerMask,
        color: Color,
        strength: f32,
    ) {
        let source = color.premultiplied(1.0);
        let full = level(strength);
        self.masked_rows(
            rect,
            mask,
            |raster, y, start, end| raster.replace_span(y, start, end, source, full),
            |raster, x, y, coverage| {
                raster.replace_span(y, x, x + 1, source, div255(full * u32::from(coverage)));
            },
        );
    }

    /// 整像素对齐的圆角矩形在裁剪框里盖到的像素：盖满的一段段交给 `span`（行、起、止），角上没盖满的逐个交给
    /// `pixel`（x、y、覆盖率）。
    fn masked_rows(
        &mut self,
        rect: Rect,
        mask: &CornerMask,
        span: impl Fn(&mut Self, i32, i32, i32),
        pixel: impl Fn(&mut Self, i32, i32, u8),
    ) {
        let area = rect.intersect(self.clip);
        if area.is_empty() {
            return;
        }
        let size = mask.size;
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
                span(self, y, area.x, area.right());
                continue;
            };
            let row = &mask.coverage[(mask_row * size) as usize..((mask_row + 1) * size) as usize];
            // 角里覆盖率满了的那几列并进中间整段填，只有边上那几个逐个混。
            let solid_from = mask.solid_from[mask_row as usize];
            let left_end = (rect.x + solid_from).min(left_end);
            let right_start = (rect.right() - solid_from).max(right_start);
            for x in area.x..left_end.min(area.right()) {
                let coverage = row[(x - rect.x) as usize];
                if coverage > 0 {
                    pixel(self, x, y, coverage);
                }
            }
            span(self, y, left_end.max(area.x), right_start.min(area.right()));
            for x in right_start.max(area.x)..area.right() {
                let coverage = row[(rect.right() - 1 - x) as usize];
                if coverage > 0 {
                    pixel(self, x, y, coverage);
                }
            }
        }
    }

    /// 边缘不在整像素上的形状（缩放中）：每行中间覆盖率只取决于这一行的那段整段填，两头和角上
    /// 的像素逐个算。查不了表：小数位置一变覆盖率就变。
    pub(crate) fn fill_shape(&mut self, shape: &RoundedShape, color: Color) {
        self.shape_rows(
            shape,
            |raster, y, start, end, coverage| {
                raster.fill_span(y, start, end, color.premultiplied(coverage));
            },
            |raster, x, y, coverage| raster.blend_pixel(x, y, color.premultiplied(coverage)),
        );
    }

    /// 同 [`Self::fill_shape`]，盖到的像素从原来的换成 `color`（换到 `strength` 那几成），不和原来的混；没盖满的按
    /// 覆盖率再少换一些。
    pub(crate) fn replace_shape(&mut self, shape: &RoundedShape, color: Color, strength: f32) {
        let source = color.premultiplied(1.0);
        self.shape_rows(
            shape,
            |raster, y, start, end, coverage| {
                raster.replace_span(y, start, end, source, level(coverage * strength));
            },
            |raster, x, y, coverage| {
                raster.replace_span(y, x, x + 1, source, level(coverage * strength));
            },
        );
    }

    /// 形状在裁剪框里盖到的像素：每行中间盖得一样多的一段交给 `span`（行、起、止、覆盖率），两头和角上的逐个交给
    /// `pixel`（x、y、覆盖率）。
    fn shape_rows(
        &mut self,
        shape: &RoundedShape,
        span: impl Fn(&mut Self, i32, i32, i32, f32),
        pixel: impl Fn(&mut Self, i32, i32, f32),
    ) {
        let area = shape.pixel_bounds().intersect(self.clip);
        let each = |raster: &mut Self, y: i32, from: i32, to: i32| {
            for x in from..to {
                let coverage = shape.coverage(x, y);
                if coverage > 0.0 {
                    pixel(raster, x, y, coverage);
                }
            }
        };
        for y in area.y..area.bottom() {
            let Some((reach_start, reach_end)) = shape.row_reach(y) else {
                continue;
            };
            let reach_start = reach_start.clamp(area.x, area.right());
            let reach_end = reach_end.clamp(reach_start, area.right());
            let (start, end, coverage) = shape.row_interior(y);
            let start = start.clamp(reach_start, reach_end);
            let end = end.clamp(start, reach_end);
            each(self, y, reach_start, start);
            if coverage > 0.0 {
                span(self, y, start, end, coverage);
            }
            each(self, y, end, reach_end);
        }
    }

    /// 外框覆盖率减去内框覆盖率。每行分几段：外框整段盖满、内框碰不到的两段（宽的一圈边的主体）和内框整段盖着的
    /// 中间（洞）覆盖率只取决于这一行，整段算；只有外框、内框的边和角上的像素逐个算。一圈很宽时（悬停底从垫满
    /// 掏空成一圈那几帧）逐个算的只是边，不是整条边宽。
    pub(crate) fn stroke_shape(
        &mut self,
        outer: &RoundedShape,
        inner: &RoundedShape,
        color: Color,
    ) {
        let area = outer.pixel_bounds().intersect(self.clip);
        let clamp = |x: i32| x.clamp(area.x, area.right());
        for y in area.y..area.bottom() {
            let Some((reach_start, reach_end)) = outer.row_reach(y) else {
                continue;
            };
            let reach_start = clamp(reach_start);
            let reach_end = clamp(reach_end).max(reach_start);
            let (outer_start, outer_end, outer_row) = outer.row_interior(y);
            let outer_start = outer_start.clamp(reach_start, reach_end);
            let outer_end = outer_end.clamp(outer_start, reach_end);
            let within = |x: i32, from: i32| x.clamp(from, outer_end);
            // 从左到右的断点：外框中段起点、内框碰到这一行的起点、洞（内框整段盖着）的起点和终点、内框碰到的终点、
            // 外框中段终点。内框碰不到这一行时外框中段整段一样。
            let (solid_end, hole_start, hole_end, tail_start, inner_row) = match inner.row_reach(y)
            {
                Some((reach_start, reach_end)) => {
                    let solid_end = within(reach_start, outer_start);
                    let (start, end, inner_row) = inner.row_interior(y);
                    let (hole_start, hole_end, inner_row) = match end > start {
                        true => {
                            let start = within(start, solid_end);
                            (start, within(end, start), inner_row)
                        }
                        false => {
                            let reach = within(reach_end, solid_end);
                            (reach, reach, 0.0)
                        }
                    };
                    (
                        solid_end,
                        hole_start,
                        hole_end,
                        within(reach_end, hole_end),
                        inner_row,
                    )
                }
                None => (outer_end, outer_end, outer_end, outer_end, 0.0),
            };
            let each = |raster: &mut Self, from: i32, to: i32| {
                for x in from..to {
                    let coverage = outer.coverage(x, y) * (1.0 - inner.coverage(x, y));
                    if coverage > 0.0 {
                        raster.blend_pixel(x, y, color.premultiplied(coverage));
                    }
                }
            };
            let span = |raster: &mut Self, from: i32, to: i32, coverage: f32| {
                if coverage > 0.0 && to > from {
                    raster.fill_span(y, from, to, color.premultiplied(coverage));
                }
            };
            each(self, reach_start, outer_start);
            span(self, outer_start, solid_end, outer_row);
            each(self, solid_end, hole_start);
            span(self, hole_start, hole_end, outer_row * (1.0 - inner_row));
            each(self, hole_end, tail_start);
            span(self, tail_start, outer_end, outer_row);
            each(self, outer_end, reach_end);
        }
    }

    /// 整像素对齐、整像素宽的一圈边：外框盖住的减去内框盖住的，两框的角都查表。每行只碰内框外面那两段
    /// （内框在这一行是角时连同它的角那一段），中间外框、内框都盖满，不碰。
    pub(crate) fn stroke_ring(&mut self, masks: &RingMasks, color: Color) {
        let (outer, outer_mask) = (masks.outer.0, &*masks.outer.1);
        let (inner, inner_mask) = (masks.inner.0, &*masks.inner.1);
        let area = outer.intersect(self.clip);
        if area.is_empty() {
            return;
        }
        let solid = color.premultiplied(1.0);
        let scaled = |coverage: u8| {
            solid.map(|channel| div255(u32::from(channel) * u32::from(coverage)) as u8)
        };
        for y in area.y..area.bottom() {
            let inner_row = y >= inner.y && y < inner.bottom();
            // 内框没到这一行：整行就是外框的一行。
            let (left_end, right_start) = if inner_row {
                let reach = |rect: Rect, mask: &CornerMask| match row_corner(rect, mask, y) {
                    true => mask.size,
                    false => 0,
                };
                let left =
                    (inner.x + reach(inner, inner_mask)).max(outer.x + reach(outer, outer_mask));
                let right = (inner.right() - reach(inner, inner_mask))
                    .min(outer.right() - reach(outer, outer_mask));
                (left, right.max(left))
            } else {
                let reach = match row_corner(outer, outer_mask, y) {
                    true => outer_mask.size,
                    false => 0,
                };
                let left = outer.x + reach;
                (left, (outer.right() - reach).max(left))
            };
            let pixels =
                (area.x..left_end.min(area.right())).chain(right_start.max(area.x)..area.right());
            for x in pixels {
                let cover = mask_coverage(outer, outer_mask, x, y);
                let hole = match inner_row {
                    true => mask_coverage(inner, inner_mask, x, y),
                    false => 0,
                };
                let coverage = cover.saturating_sub(hole);
                if coverage > 0 {
                    self.blend_pixel(x, y, scaled(coverage));
                }
            }
            if !inner_row {
                self.fill_span(
                    y,
                    left_end.max(area.x),
                    right_start.min(area.right()),
                    solid,
                );
            }
        }
    }

    /// 按 8 位覆盖率蒙版（`target` 那么大，一行接一行）画一块颜色。
    pub(crate) fn draw_mask(&mut self, target: Rect, mask: &[u8], color: Color) {
        let area = target.intersect(self.clip);
        if area.is_empty() {
            return;
        }
        let solid = u32::from_le_bytes(color.premultiplied(1.0));
        let fade = self.fade;
        for y in area.y..area.bottom() {
            let from = (y - target.y) * target.width + area.x - target.x;
            let coverages = &mask[from as usize..][..area.width as usize];
            let span = self.span_mut(y, area.x, area.right());
            for (pixel, coverage) in span.as_chunks_mut::<4>().0.iter_mut().zip(coverages) {
                if *coverage != 0 {
                    let source = scale_channels(solid, u32::from(*coverage));
                    blend(pixel, scale_channels(source, fade).to_le_bytes());
                }
            }
        }
    }

    /// `target` 那么大的蒙版绕它的中心顺时针转 `turn`（弧度）再按 `color` 盖：每个像素的中心转回到蒙版上，
    /// 取周围四格按远近混（双线性），蒙版外面算没盖。显卡上一模一样地算（`sprites.wgsl` 的转着的蒙版）。
    pub(crate) fn draw_turned_mask(&mut self, target: Rect, mask: &[u8], turn: f32, color: Color) {
        let area = target.turned(turn).intersect(self.clip);
        let solid = color.premultiplied(1.0);
        let (sin, cos) = turn.sin_cos();
        let (width, height) = (target.width, target.height);
        let half = (width as f32 / 2.0, height as f32 / 2.0);
        let center = (target.x as f32 + half.0, target.y as f32 + half.1);
        let texel = |x: i32, y: i32| match (0..width).contains(&x) && (0..height).contains(&y) {
            true => f32::from(mask[(y * width + x) as usize]),
            false => 0.0,
        };
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let (dx, dy) = (x as f32 + 0.5 - center.0, y as f32 + 0.5 - center.1);
                let across = cos * dx + sin * dy + half.0 - 0.5;
                let down = cos * dy - sin * dx + half.1 - 0.5;
                let (left, top) = (across.floor(), down.floor());
                let (across, down) = (across - left, down - top);
                let (left, top) = (left as i32, top as i32);
                let row = |y: i32| texel(left, y) + (texel(left + 1, y) - texel(left, y)) * across;
                let (upper, lower) = (row(top), row(top + 1));
                let coverage = (upper + (lower - upper) * down).round() as u32;
                if coverage == 0 {
                    continue;
                }
                let scale = |channel: u8| div255(u32::from(channel) * coverage) as u8;
                self.blend_pixel(x, y, solid.map(scale));
            }
        }
    }

    /// 非预乘的 RGBA 位图（彩色表情字形），`target` 那么大：预乘、换成画布的字节顺序再混。
    pub(crate) fn draw_rgba(&mut self, target: Rect, rgba: &[u8]) {
        let area = target.intersect(self.clip);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let index =
                    ((y - target.y) as usize * target.width as usize + (x - target.x) as usize) * 4;
                let alpha = u32::from(rgba[index + 3]);
                if alpha == 0 {
                    continue;
                }
                let premultiply = |channel: u8| div255(u32::from(channel) * alpha) as u8;
                self.blend_pixel(
                    x,
                    y,
                    [
                        premultiply(rgba[index + 2]),
                        premultiply(rgba[index + 1]),
                        premultiply(rgba[index]),
                        alpha as u8,
                    ],
                );
            }
        }
    }
}

/// 圆角矩形（占 `frame`，角的覆盖率表 `mask`）在像素 (`x`, `y`) 上盖了多少（0..=255）：四个角查表（左上角那张
/// 翻过来用），别处是满的。分法和带圆角的图片一样（[`Raster::draw_image`]）。
fn corner_cover(frame: Rect, mask: &CornerMask, x: i32, y: i32) -> u32 {
    let size = mask.size;
    let middle = (frame.y + size).min(frame.bottom())..(frame.bottom() - size).max(frame.y + size);
    let row = match y {
        _ if middle.contains(&y) => return 255,
        _ if y < middle.start => y - frame.y,
        _ => frame.bottom() - 1 - y,
    };
    let column = if x < frame.x + size {
        x - frame.x
    } else if x >= frame.right() - size {
        frame.right() - 1 - x
    } else {
        return 255;
    };
    u32::from(mask.coverage[(row * size + column) as usize])
}

fn blend(destination: &mut [u8], source: [u8; 4]) {
    let keep = 255 - u32::from(source[3]);
    let below = u32::from_le_bytes(destination.try_into().expect("一个像素四个字节"));
    let blended = u32::from_le_bytes(source) + scale_channels(below, keep);
    destination.copy_from_slice(&blended.to_le_bytes());
}

/// 四个通道各乘 `keep / 255`（四舍五入，和 [`div255`] 逐个算的结果一样）。两个通道一组塞进一个
/// u32 一起乘：每组 16 位放得下 255 × 255 + 128，半透明的大块（悬停的淡底）快好几倍。
pub(crate) fn scale_channels(pixel: u32, keep: u32) -> u32 {
    let low = (pixel & 0x00ff_00ff) * keep + 0x0080_0080;
    let low = ((low + ((low >> 8) & 0x00ff_00ff)) >> 8) & 0x00ff_00ff;
    let high = ((pixel >> 8) & 0x00ff_00ff) * keep + 0x0080_0080;
    let high = (high + ((high >> 8) & 0x00ff_00ff)) & 0xff00_ff00;
    low | high
}

/// 0..=1 的几成换成 0..=255。
fn level(share: f32) -> u32 {
    (share * 255.0 + 0.5) as u32
}

/// `value / 255` 四舍五入，不做除法。
pub(crate) fn div255(value: u32) -> u32 {
    let value = value + 128;
    (value + (value >> 8)) >> 8
}

/// 第 `y` 行落在 `rect` 的上、下两排角里。
fn row_corner(rect: Rect, mask: &CornerMask, y: i32) -> bool {
    (y - rect.y).min(rect.bottom() - 1 - y) < mask.size
}

/// 整像素对齐的圆角矩形 `rect` 在 `(x, y)` 的覆盖率（0..=255）：角里按离它最近的那个角查表（另外三个角是
/// 左上角的镜像），别处在里面就是满的。
fn mask_coverage(rect: Rect, mask: &CornerMask, x: i32, y: i32) -> u8 {
    if x < rect.x || x >= rect.right() || y < rect.y || y >= rect.bottom() {
        return 0;
    }
    let column = (x - rect.x).min(rect.right() - 1 - x);
    let row = (y - rect.y).min(rect.bottom() - 1 - y);
    if column < mask.size && row < mask.size {
        mask.coverage[(row * mask.size + column) as usize]
    } else {
        255
    }
}

/// 画到的范围（`bounds`，空的不算）互相叠着的连成一块：给出（这块的代号、第几步），同一块的代号相同。
/// 按左边排好扫过去，每一步只和前面扫过、右边还伸到它这里的比：一行字一个挨一个，比的次数跟着叠的多少
/// 走，不是步数的平方。
fn overlapping(bounds: &[Rect]) -> Vec<(usize, usize)> {
    let mut parent: Vec<usize> = (0..bounds.len()).collect();
    fn root(parent: &mut [usize], mut index: usize) -> usize {
        while parent[index] != index {
            parent[index] = parent[parent[index]];
            index = parent[index];
        }
        index
    }
    let mut order: Vec<usize> = (0..bounds.len())
        .filter(|index| !bounds[*index].is_empty())
        .collect();
    order.sort_unstable_by_key(|index| bounds[*index].x);
    let mut open: Vec<usize> = Vec::new();
    for &index in &order {
        let rect = bounds[index];
        open.retain(|other| bounds[*other].right() > rect.x);
        for &other in &open {
            if bounds[other].intersects(rect) {
                let (a, b) = (root(&mut parent, index), root(&mut parent, other));
                parent[a] = b;
            }
        }
        open.push(index);
    }
    order
        .into_iter()
        .map(|index| (root(&mut parent, index), index))
        .collect()
}
