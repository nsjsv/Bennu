//! 程序自己画的窗口外框：内容外面一圈透明边上的阴影，内容边上的细边框，内容的圆角。
//!
//! 应用只管画内容，画布就是内容那么大；交给合成器时由平台用 [`Frame`] 把内容放进带阴影的
//! 那一圈里：内容中间原样拷，圆角外切掉、露出底下的阴影，最外一圈描上边框。

use crate::corner::RoundedShape;
use crate::shadow::ShadowField;
use crate::{Canvas, Color, Rect, Shape, Size};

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

    /// 把画布上 `rect`（画布坐标）那块放进整个表面的像素 `target`（和画布一样的字节顺序，一行
    /// `surface_size().width` 个像素）。
    pub fn compose(
        &self,
        canvas: &Canvas,
        rect: Rect,
        target: &mut [u8],
        border: Color,
        shadow: Color,
    ) {
        let rect = rect.intersect(canvas.bounds());
        let surface_width = self.surface.width as usize;
        let canvas_width = canvas.width() as usize;
        let source = canvas.pixels();
        let (offset_x, offset_y) = (self.content.x, self.content.y);
        for y in rect.y..rect.bottom() {
            let surface_y = y + offset_y;
            let (start, end, coverage) = self.inner.row_interior(surface_y);
            // 这一行里内框整段盖满的部分：没有边框、没有圆角，原样拷。
            let (plain_start, plain_end) = if coverage >= 1.0 {
                (
                    (start - offset_x).clamp(rect.x, rect.right()),
                    (end - offset_x).clamp(rect.x, rect.right()),
                )
            } else {
                (rect.x, rect.x)
            };
            let plain_end = plain_end.max(plain_start);
            if plain_end > plain_start {
                let from = (y as usize * canvas_width + plain_start as usize) * 4;
                let to =
                    (surface_y as usize * surface_width + (plain_start + offset_x) as usize) * 4;
                let length = (plain_end - plain_start) as usize * 4;
                target[to..to + length].copy_from_slice(&source[from..from + length]);
            }
            for x in (rect.x..plain_start).chain(plain_end..rect.right()) {
                let from = (y as usize * canvas_width + x as usize) * 4;
                let content: [u8; 4] = source[from..from + 4].try_into().expect("四个字节");
                let pixel = self.edge_pixel(x + offset_x, surface_y, content, border, shadow);
                let to = (surface_y as usize * surface_width + (x + offset_x) as usize) * 4;
                target[to..to + 4].copy_from_slice(&pixel);
            }
        }
    }

    /// `region`（表面坐标）里内容外面的像素：只有阴影。只走内容上下的整行和左右两段。
    pub fn compose_margins(&self, region: Rect, target: &mut [u8], shadow: Color) {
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

#[cfg(test)]
mod tests {
    use super::{Frame, FrameGeometry};
    use crate::{Canvas, Color, Rect, Size};

    fn geometry() -> FrameGeometry {
        FrameGeometry {
            margin: 20,
            radius: 12.0,
            sigma: 6.0,
            offset: 2,
            border: 1.0,
        }
    }

    fn composed(canvas: &Canvas, frame: &Frame) -> Vec<u8> {
        let size = frame.surface_size();
        let mut target = vec![0; (size.width * size.height * 4) as usize];
        let border = Color::rgba(1.0, 1.0, 1.0, 0.5);
        let shadow = Color::rgba(0.0, 0.0, 0.0, 0.4);
        frame.compose_margins(
            Rect::new(0, 0, size.width as i32, size.height as i32),
            &mut target,
            shadow,
        );
        frame.compose(canvas, canvas.bounds(), &mut target, border, shadow);
        target
    }

    /// 表面上 `(x, y)` 那一点：R、G、B、A。
    fn pixel(target: &[u8], width: u32, x: i32, y: i32) -> [u8; 4] {
        let index = ((y as u32 * width + x as u32) * 4) as usize;
        let [b, g, r, a] = target[index..index + 4].try_into().unwrap();
        [r, g, b, a]
    }

    #[test]
    fn content_middle_is_copied_and_corners_show_the_shadow() {
        let mut canvas = Canvas::new(100, 60);
        let bounds = canvas.bounds();
        canvas
            .painter(bounds)
            .fill_rect(bounds, Color::hex(0x3366cc));
        let frame = Frame::new(
            Size {
                width: 100,
                height: 60,
            },
            geometry(),
        );
        let target = composed(&canvas, &frame);
        let width = frame.surface_size().width;
        assert_eq!(
            frame.surface_size(),
            Size {
                width: 140,
                height: 100
            }
        );
        // 中间原样。
        assert_eq!(pixel(&target, width, 70, 50), [0x33, 0x66, 0xcc, 255]);
        // 内容最外一圈描了边框（比内容亮）。
        let edge = pixel(&target, width, 70, 20);
        assert!(edge[0] > 0x33 && edge[3] == 255, "{edge:?}");
        // 圆角外面不是内容色，是半透明的阴影。
        let corner = pixel(&target, width, 20, 20);
        assert!(corner[3] < 255 && corner[2] < 0xcc, "{corner:?}");
        // 下面阴影比上面浓（往下偏）、离得越远越淡。
        let below = pixel(&target, width, 70, 81)[3];
        let above = pixel(&target, width, 70, 18)[3];
        let far = pixel(&target, width, 70, 97)[3];
        assert!(below > above && below > far, "{below} {above} {far}");
    }

    /// 只合成一小块和整块合成，那一小块里的像素一样。
    #[test]
    fn composing_a_part_matches_composing_everything() {
        let mut canvas = Canvas::new(100, 60);
        let bounds = canvas.bounds();
        canvas
            .painter(bounds)
            .fill_rect(bounds, Color::hex(0x204060));
        canvas
            .painter(bounds)
            .fill_rect(Rect::new(0, 0, 30, 30), Color::hex(0xffcc00));
        let frame = Frame::new(
            Size {
                width: 100,
                height: 60,
            },
            geometry(),
        );
        let whole = composed(&canvas, &frame);
        let size = frame.surface_size();
        let mut part = vec![0; (size.width * size.height * 4) as usize];
        let border = Color::rgba(1.0, 1.0, 1.0, 0.5);
        let shadow = Color::rgba(0.0, 0.0, 0.0, 0.4);
        frame.compose(&canvas, Rect::new(0, 0, 25, 18), &mut part, border, shadow);
        for y in 20..38 {
            for x in 20..45 {
                assert_eq!(
                    pixel(&part, size.width, x, y),
                    pixel(&whole, size.width, x, y),
                    "({x}, {y})"
                );
            }
        }
    }
}
