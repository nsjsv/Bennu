use crate::painting::{PaintTarget, Painting, Rasterizer, Recorder};
use crate::scene::{self, Step};
use crate::shadow::ShadowShades;
use crate::{Axis, Image, Rect, Shift};

/// 整个窗口的像素，预乘透明度，一行接一行。一个像素四个字节：B、G、R、A，就是小端机器上的 32 位
/// ARGB：Wayland 合成器都得收这种共享内存格式，X 的真彩色窗口也是这个顺序，交出去原样拷，不用逐像素
/// 换红蓝，软件合成的合成器也不用换算（RGBA 顺序的要它慢好几倍的通用路径）。
///
/// 这种自己留着像素，给图标、拖出去的图和测试用；窗口直接画在交给系统的内存上（[`crate::WindowPixels`]）。
pub struct Canvas {
    pixels: Pixels,
    recorder: Recorder,
    /// 见 [`PaintTarget::fresh`]。
    fresh: bool,
}

/// 画布的像素那一半：记下的几步在这里落成像素（分条、按需叫几个线程，见 [`crate::scene`]）。
struct Pixels {
    width: u32,
    height: u32,
    data: Vec<u8>,
    /// 模糊用的缓冲区。
    blur: crate::blur::BlurBuffers,
    /// 再画时查的整块阴影，跨帧留着。
    shades: ShadowShades,
}

impl Rasterizer for Pixels {
    fn rasterize(&mut self, steps: &[Step], regions: &[Rect]) {
        self.shades.prepare(steps);
        let (data, width) = (&mut self.data, self.width as i32);
        scene::rasterize(steps, data, width, regions, &mut self.blur);
    }
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            pixels: Pixels {
                width,
                height,
                data: vec![0; width as usize * height as usize * 4],
                blur: Default::default(),
                shades: ShadowShades::default(),
            },
            recorder: Recorder::default(),
            fresh: true,
        }
    }

    /// 尺寸变了时内容作废（[`PaintTarget::fresh`]），调用方要整帧重画；记的时候查的缓存留着。
    pub fn resize(&mut self, width: u32, height: u32) {
        if (width, height) != (self.pixels.width, self.pixels.height) {
            self.pixels = Canvas::new(width, height).pixels;
            self.fresh = true;
        }
    }

    pub fn width(&self) -> u32 {
        self.pixels.width
    }

    pub fn height(&self) -> u32 {
        self.pixels.height
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width() as i32, self.height() as i32)
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels.data
    }

    /// `(x, y)` 那一点：预乘的 R、G、B、A（不用知道画布里的字节顺序）。
    pub fn rgba_at(&self, x: u32, y: u32) -> [u8; 4] {
        let index = (y as usize * self.width() as usize + x as usize) * 4;
        let [b, g, r, a] = self.pixels.data[index..index + 4]
            .try_into()
            .expect("四个字节");
        [r, g, b, a]
    }

    /// `area`（在画布里）那块裁成一张图片。
    pub fn image(&self, area: Rect) -> Image {
        let area = area.intersect(self.bounds());
        Image::premultiplied(area.width as u32, area.height as u32, self.region(area))
    }

    /// `area`（在画布里）的像素，一行接一行，和 [`Self::pixels`] 一样的字节顺序。
    pub fn region(&self, area: Rect) -> Vec<u8> {
        let area = area.intersect(self.bounds());
        let stride = self.width() as usize * 4;
        let mut region = Vec::with_capacity(area.area() as usize * 4);
        for y in area.y..area.bottom() {
            let start = y as usize * stride + area.x as usize * 4;
            region.extend_from_slice(&self.pixels.data[start..start + area.width as usize * 4]);
        }
        region
    }

    /// 在 `clip` 里画：返回的画笔用完时画上去（见 [`Painting`]）。
    pub fn painter(&mut self, clip: Rect) -> Painting<'_> {
        self.painting().only(clip)
    }

    /// 一帧里画好几块（[`Painting::region`]），用完时一起画上去。
    pub fn painting(&mut self) -> Painting<'_> {
        let bounds = self.bounds();
        self.fresh = false;
        Painting::new(&mut self.recorder, &mut self.pixels, bounds)
    }

    /// 把 `area` 里的像素整体挪 `shift`，返回没有像素挪进来的那一条（保留着旧像素），调用方负责重画。
    /// 滚动时这样只需要画新露出的一条，而不是重排、重画整个列表。
    pub fn shift_pixels(&mut self, area: Rect, shift: Shift) -> Rect {
        let (area, width) = (area.intersect(self.bounds()), self.width() as i32);
        shift_pixels(&mut self.pixels.data, width, area, shift)
    }
}

/// 见 [`Canvas::shift_pixels`]：`pixels` 一行 `stride` 个像素。
pub(crate) fn shift_pixels(pixels: &mut [u8], stride: i32, area: Rect, shift: Shift) -> Rect {
    let Shift { axis, by } = shift;
    let length = match axis {
        Axis::Horizontal => area.width,
        Axis::Vertical => area.height,
    };
    if by.abs() >= length {
        return area;
    }
    let at = |x: i32, y: i32| (y as usize * stride as usize + x as usize) * 4;
    match axis {
        Axis::Horizontal => {
            let kept = (area.width - by.abs()) as usize * 4;
            let (from, to) = match by > 0 {
                true => (area.x, area.x + by),
                false => (area.x - by, area.x),
            };
            for y in area.y..area.bottom() {
                let from = at(from, y);
                pixels.copy_within(from..from + kept, at(to, y));
            }
        }
        Axis::Vertical => {
            let len = area.width as usize * 4;
            let mut copy_row = |y: i32| {
                let from = at(area.x, y - by);
                pixels.copy_within(from..from + len, at(area.x, y));
            };
            // 从挪过去的那一头起拷，不盖掉还没拷的。
            match by > 0 {
                true => (area.y + by..area.bottom()).rev().for_each(&mut copy_row),
                false => (area.y..area.bottom() + by).for_each(&mut copy_row),
            }
        }
    }
    let (x, y) = match (axis, by > 0) {
        (Axis::Horizontal, false) => (area.right() + by, area.y),
        (Axis::Vertical, false) => (area.x, area.bottom() + by),
        (Axis::Horizontal | Axis::Vertical, true) => (area.x, area.y),
    };
    match axis {
        Axis::Horizontal => Rect::new(x, y, by.abs(), area.height),
        Axis::Vertical => Rect::new(x, y, area.width, by.abs()),
    }
}

impl PaintTarget for Canvas {
    fn bounds(&self) -> Rect {
        Canvas::bounds(self)
    }

    fn fresh(&self) -> bool {
        self.fresh
    }

    /// 只有一张，上一帧的都在上面。
    fn missing(&self) -> &[Rect] {
        &[]
    }

    fn shift_pixels(&mut self, area: Rect, shift: Shift) -> Rect {
        Canvas::shift_pixels(self, area, shift)
    }

    fn painting(&mut self) -> Painting<'_> {
        Canvas::painting(self)
    }
}

#[cfg(test)]
#[path = "canvas_tests.rs"]
mod tests;
