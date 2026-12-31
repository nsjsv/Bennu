//! 程序自己画的窗口外框：内容外面一圈透明边上的阴影，内容边上的细边框，内容的圆角。
//!
//! 应用只管画内容，画布就是内容那么大，在整个表面里往里缩一圈；画好以后再用 [`Frame`] 盖上外框：圆角外切掉、
//! 露出底下的阴影，最外一圈描上边框，外面那一圈画阴影。

use std::ops::Range;

use crate::corner::RoundedShape;
use crate::shadow::ShadowField;
use crate::{Color, Damage, Rect, Shape, Size};

/// 外框的颜色和圆角，由应用按自己的配色给（逻辑像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStyle {
    pub radius: f32,
    pub border: Color,
    pub shadow: Color,
}

impl Default for FrameStyle {
    fn default() -> Self {
        Self {
            radius: 12.0,
            border: Color::rgba(0.0, 0.0, 0.0, 0.14),
            shadow: Color::rgba(0.0, 0.0, 0.0, 0.35),
        }
    }
}

/// 外框的尺寸（物理像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameGeometry {
    /// 内容外面留多宽一圈画阴影。
    pub margin: i32,
    pub radius: f32,
    pub sigma: f32,
    /// 阴影往下偏多少（光从上面来）。
    pub offset: i32,
    pub border: f32,
}

/// 一帧里的外框和它的颜色。
pub struct Decorated<'a> {
    pub frame: &'a Frame,
    pub border: Color,
    pub shadow: Color,
}

impl Decorated<'_> {
    /// 内容画好了（`target` 是整个表面，一行 `surface_size().width` 个像素），把拿掉的那几段（[`FrameEdge::uncover`]）
    /// 盖回去。`changed`（表面坐标）以外的内容和上次一样。
    pub(crate) fn cover(&self, edge: &mut FrameEdge, changed: &Damage, target: &mut [u8]) {
        let frame = self.frame;
        let stride = frame.surface.width as usize;
        for index in edge.bare.drain(..) {
            let span = &mut edge.spans[index];
            span.bare = false;
            let under = &mut edge.content[span.first..][..span.length()];
            let over = &mut edge.covered[span.first..][..span.length()];
            for rect in changed.rects() {
                if span.y < rect.y || span.y >= rect.bottom() {
                    continue;
                }
                for x in span.start.max(rect.x)..span.end.min(rect.right()) {
                    let index = (x - span.start) as usize;
                    let at = (span.y as usize * stride + x as usize) * 4;
                    under[index] = target[at..at + 4].try_into().expect("四个字节");
                    over[index] =
                        frame.edge_pixel(x, span.y, under[index], self.border, self.shadow);
                }
            }
            target[span.bytes(stride)].copy_from_slice(over.as_flattened());
        }
    }
}

pub struct Frame {
    surface: Size,
    content: Rect,
    outer: RoundedShape,
    inner: RoundedShape,
    /// 阴影：错开以后的形状、它的角半径、σ（见 [`Frame::shadow`]）。
    shadow: (Rect, f32, f32),
    ring: ShadowRing,
}

impl Frame {
    pub fn new(content: Size, geometry: FrameGeometry) -> Self {
        let margin = geometry.margin;
        let surface = Size {
            width: content.width + 2 * margin as u32,
            height: content.height + 2 * margin as u32,
        };
        let content = Rect::new(margin, margin, content.width as i32, content.height as i32);
        let outer = RoundedShape::new(content, geometry.radius, 0.0);
        let inner = RoundedShape::new(
            content,
            (geometry.radius - geometry.border).max(0.0),
            geometry.border,
        );
        let field = ShadowField::new(content, geometry.offset, geometry.radius, geometry.sigma);
        // 内容中间（离边超过圆角那么远）一定被内容盖住，用不着阴影。
        let keep_out = content.inset(geometry.radius.ceil() as i32 * 2 + 1);
        let (shape, corner, sigma, _) = field.params();
        Self {
            surface,
            content,
            outer,
            inner,
            shadow: (shape, corner, sigma),
            ring: ShadowRing::new(surface, keep_out, &field),
        }
    }

    pub fn surface_size(&self) -> Size {
        self.surface
    }

    /// 内容在整个表面里的位置。
    pub fn content(&self) -> Rect {
        self.content
    }

    /// 给别的画法照着画的（表面坐标）：内容的外形（圆角外面切掉）和边框的内沿（两者之间描边框）。
    pub fn outline(&self) -> (Shape, Shape) {
        (self.outer.view(), self.inner.view())
    }

    /// 给别的画法照着画的：阴影是圆角矩形（表面坐标、角半径）做 σ 的高斯模糊，浓度按 1/255 一档取整。
    pub fn shadow(&self) -> (Rect, f32, f32) {
        self.shadow
    }

    /// 内容第 `y` 行（表面坐标）里外框盖到的两段：中间内框整段盖满，没有边框、没有圆角。
    fn covered_spans(&self, y: i32) -> [(i32, i32); 2] {
        let (left, right) = (self.content.x, self.content.right());
        let (start, end, coverage) = self.inner.row_interior(y);
        if coverage < 1.0 {
            return [(left, right), (right, right)];
        }
        let start = start.clamp(left, right);
        [(left, start), (end.clamp(start, right), right)]
    }

    /// `region`（表面坐标）里内容外面的像素：只有阴影。只走内容上下的整行和左右两段。
    pub(crate) fn compose_margins(&self, region: Rect, target: &mut [u8], shadow: Color) {
        let region = region.intersect(Rect::new(
            0,
            0,
            self.surface.width as i32,
            self.surface.height as i32,
        ));
        let surface_width = self.surface.width as usize;
        let shades = shade_table(shadow);
        let content = self.content;
        for y in region.y..region.bottom() {
            let spans = if y < content.y || y >= content.bottom() {
                [(region.x, region.right()), (0, 0)]
            } else {
                [
                    (region.x, region.right().min(content.x)),
                    (region.x.max(content.right()), region.right()),
                ]
            };
            for (start, end) in spans {
                for x in start..end {
                    let to = (y as usize * surface_width + x as usize) * 4;
                    target[to..to + 4].copy_from_slice(&shades[usize::from(self.ring.alpha(x, y))]);
                }
            }
        }
    }

    /// 内容边上的像素：先描边框，再按圆角切，切掉的地方露出底下的阴影。
    fn edge_pixel(
        &self,
        x: i32,
        y: i32,
        content: [u8; 4],
        border: Color,
        shadow: Color,
    ) -> [u8; 4] {
        let shape = self.outer.coverage(x, y);
        let ring = shape * (1.0 - self.inner.coverage(x, y));
        let line = border.premultiplied(ring);
        let keep = 255 - u32::from(line[3]);
        let outlined: [u32; 4] = std::array::from_fn(|channel| {
            u32::from(line[channel]) + (u32::from(content[channel]) * keep + 127) / 255
        });
        let under = shadow.premultiplied(f32::from(self.ring.alpha(x, y)) / 255.0);
        // 只有内容边上这几圈像素走到这里，不值得查表。阴影在内容盖住的地方已经少了那么多，直接加上；两边各自取整，
        // 合起来可能多出 1。
        let weight = (shape * 256.0) as u32;
        std::array::from_fn(|channel| {
            (((outlined[channel] * weight + 128) >> 8) + u32::from(under[channel])).min(255) as u8
        })
    }
}

/// 内容边上被边框、圆角盖住的那一圈：原来是什么、盖好了什么样。内容和外框在同一块内存里，画内容以前要先把原来的放回去，
/// 不然滚动时会把边框也挪走，半透明的也会混在盖过的颜色上。只动画到的那几段：窗口再高，闪一下光标也只碰光标那几行。
#[derive(Default)]
pub(crate) struct FrameEdge {
    /// 从上到下。
    spans: Vec<EdgeSpan>,
    /// 外框拿掉了、还没盖回去的是第几段。
    bare: Vec<usize>,
    content: Vec<[u8; 4]>,
    covered: Vec<[u8; 4]>,
}

/// 一行里连着的一段（表面坐标），像素从第 `first` 个起。
struct EdgeSpan {
    y: i32,
    start: i32,
    end: i32,
    first: usize,
    /// 在 [`FrameEdge::bare`] 里：表面上现在是内容，不能再把存着的放回去。
    bare: bool,
}

impl EdgeSpan {
    fn length(&self) -> usize {
        (self.end - self.start) as usize
    }

    /// 在一行 `stride` 个像素的表面里的第几个字节到第几个字节。
    fn bytes(&self, stride: usize) -> Range<usize> {
        let first = self.y as usize * stride + self.start as usize;
        first * 4..(first + self.length()) * 4
    }
}

impl FrameEdge {
    /// 照 `frame` 盖的那一圈，像素还没记（接着整个 [`Decorated::cover`]）。
    pub(crate) fn of(frame: &Frame) -> Self {
        let mut spans = Vec::new();
        let mut pixels = 0;
        for y in frame.content.y..frame.content.bottom() {
            for (start, end) in frame.covered_spans(y) {
                if start < end {
                    let first = pixels;
                    pixels += (end - start) as usize;
                    spans.push(EdgeSpan {
                        y,
                        start,
                        end,
                        first,
                        bare: true,
                    });
                }
            }
        }
        Self {
            bare: (0..spans.len()).collect(),
            spans,
            content: vec![[0; 4]; pixels],
            covered: vec![[0; 4]; pixels],
        }
    }

    /// `area`（表面坐标）马上要画：盖在里面的那几段放回内容原来的像素。`target` 是整个表面，一行 `stride` 个像素。
    pub(crate) fn uncover(&mut self, area: Rect, target: &mut [u8], stride: u32) {
        let first = self.spans.partition_point(|span| span.y < area.y);
        let end = self.spans.partition_point(|span| span.y < area.bottom());
        for index in first..end {
            let span = &mut self.spans[index];
            if span.bare || span.start >= area.right() || span.end <= area.x {
                continue;
            }
            let under = &self.content[span.first..][..span.length()];
            target[span.bytes(stride as usize)].copy_from_slice(under.as_flattened());
            span.bare = true;
            self.bare.push(index);
        }
    }
}

/// 阴影颜色按 256 档浓度预乘好：阴影那一圈几十万个像素，每个只查一次表。
fn shade_table(shadow: Color) -> [[u8; 4]; 256] {
    std::array::from_fn(|alpha| shadow.premultiplied(alpha as f32 / 255.0))
}

/// 阴影浓度，只存内容外面和内容边上那一圈：上下整行、中间几行只存左右两段。
struct ShadowRing {
    width: i32,
    /// `[0, top)` 和 `[bottom, height)` 两段的行整行存。
    top: i32,
    bottom: i32,
    /// 中间的行只存 `[0, left)` 和 `[right, width)`。
    left: i32,
    right: i32,
    rows: Vec<u8>,
    sides: Vec<u8>,
}

impl ShadowRing {
    fn new(surface: Size, keep_out: Rect, field: &ShadowField) -> Self {
        let (width, height) = (surface.width as i32, surface.height as i32);
        let top = keep_out.y.clamp(0, height);
        let bottom = keep_out.bottom().clamp(top, height);
        let left = keep_out.x.clamp(0, width);
        let right = keep_out.right().clamp(left, width);
        let mut ring = Self {
            width,
            top,
            bottom,
            left,
            right,
            rows: vec![0; ((top + height - bottom) * width) as usize],
            sides: vec![0; ((bottom - top) * (left + width - right)) as usize],
        };
        let regions = [
            Rect::from_edges(0, 0, width, top),
            Rect::from_edges(0, bottom, width, height),
            Rect::from_edges(0, top, left, bottom),
            Rect::from_edges(right, top, width, bottom),
        ];
        for region in regions {
            field.for_each(region, |start, y, run, value| {
                let alpha = (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                for x in start..start + run {
                    match ring.index(x, y) {
                        Some(Slot::Row(index)) => ring.rows[index] = alpha,
                        Some(Slot::Side(index)) => ring.sides[index] = alpha,
                        None => {}
                    }
                }
            });
        }
        ring
    }

    fn alpha(&self, x: i32, y: i32) -> u8 {
        match self.index(x, y) {
            Some(Slot::Row(index)) => self.rows[index],
            Some(Slot::Side(index)) => self.sides[index],
            None => 0,
        }
    }

    fn index(&self, x: i32, y: i32) -> Option<Slot> {
        if x < 0 || x >= self.width || y < 0 {
            return None;
        }
        if y < self.top {
            return Some(Slot::Row((y * self.width + x) as usize));
        }
        if y >= self.bottom {
            let row = self.top + (y - self.bottom);
            let index = (row * self.width + x) as usize;
            return (index < self.rows.len()).then_some(Slot::Row(index));
        }
        let side_width = self.left + self.width - self.right;
        let column = if x < self.left {
            x
        } else if x >= self.right {
            self.left + (x - self.right)
        } else {
            return None;
        };
        Some(Slot::Side(((y - self.top) * side_width + column) as usize))
    }
}

enum Slot {
    Row(usize),
    Side(usize),
}
