//! CPU 直接画在交给系统的内存上：内容放在面的哪里、外框怎么盖上去、什么时候要从头画。内存是谁的、几块怎么轮着用由平台管。

use crate::blur::BlurBuffers;
use crate::canvas::shift_pixels;
use crate::frame::{Decorated, FrameEdge};
use crate::painting::{Painting, Rasterizer, Recorder};
use crate::scene::{self, Step};
use crate::shadow::ShadowShades;
use crate::{Damage, PaintTarget, Rect, Shift};

/// 一个面（窗口、弹出面）的画面，除了像素本身：像素在平台给的内存里，每次都要给最新的那块。
pub struct WindowPixels {
    recorder: Recorder,
    /// 模糊用的缓冲区。
    blur: BlurBuffers,
    /// 再画时查的整块阴影，跨帧留着。
    shades: ShadowShades,
    /// 整个面多大（连外框）。
    surface: (u32, u32),
    /// 内容在面里的位置。
    content: Rect,
    /// 盖在内容边上的外框，画到哪几行，那几行的要先拿掉。
    edge: FrameEdge,
    /// 见 [`PaintTarget::fresh`]。
    fresh: bool,
    /// 外框换了样子，内容没变也要整个重新盖。
    frame_changed: bool,
}

impl Default for WindowPixels {
    fn default() -> Self {
        Self {
            recorder: Recorder::default(),
            blur: BlurBuffers::default(),
            shades: ShadowShades::default(),
            surface: (0, 0),
            content: Rect::default(),
            edge: FrameEdge::default(),
            fresh: true,
            frame_changed: true,
        }
    }
}

impl WindowPixels {
    /// 内容 `size` 那么大，放在 `decorated` 里（没有外框就铺满）。面的大小、内容的位置和上次不一样时返回真：以前的像素
    /// 都不能用了，下一帧从头画。
    pub fn place(&mut self, size: (u32, u32), decorated: Option<&Decorated>) -> bool {
        let (surface, content) = match decorated {
            Some(Decorated { frame, .. }) => {
                let surface = frame.surface_size();
                ((surface.width, surface.height), frame.content())
            }
            None => (size, Rect::new(0, 0, size.0 as i32, size.1 as i32)),
        };
        if (surface, content) == (self.surface, self.content) {
            return false;
        }
        (self.surface, self.content) = (surface, content);
        self.edge = FrameEdge::default();
        (self.fresh, self.frame_changed) = (true, true);
        true
    }

    pub fn surface_size(&self) -> (u32, u32) {
        self.surface
    }

    /// 外框换了颜色、换了圆角：下一帧重新盖。
    pub fn change_frame(&mut self) {
        self.frame_changed = true;
    }

    /// 在 `pixels`（整个面，上一帧的画面在里面）上画一帧：`paint` 画内容、报告内容变了哪几块。返回面上变了的。
    pub fn paint(
        &mut self,
        pixels: &mut [u8],
        decorated: Option<&Decorated>,
        paint: impl FnOnce(&mut dyn PaintTarget) -> Damage,
    ) -> Damage {
        let (width, _) = self.surface;
        if self.frame_changed {
            self.edge.uncover(self.bounds(), pixels, width);
        }
        let painted = paint(&mut Sheet {
            recorder: &mut self.recorder,
            pixels: SheetPixels {
                surface: Surface {
                    pixels: &mut *pixels,
                    stride: width,
                    content: self.content,
                    edge: &mut self.edge,
                },
                blur: &mut self.blur,
                shades: &mut self.shades,
            },
            fresh: &mut self.fresh,
        });
        let mut changed = Damage::default();
        if std::mem::take(&mut self.frame_changed) {
            changed.add(self.bounds());
            self.edge = FrameEdge::default();
            if let Some(Decorated { frame, shadow, .. }) = decorated {
                self.edge = FrameEdge::of(frame);
                frame.compose_margins(self.bounds(), pixels, *shadow);
            }
        } else {
            for rect in painted.rects() {
                changed.add(rect.translate(self.content.x, self.content.y));
            }
        }
        if let Some(decorated) = decorated {
            decorated.cover(&mut self.edge, &changed, pixels);
        }
        changed
    }

    fn bounds(&self) -> Rect {
        let (width, height) = self.surface;
        Rect::new(0, 0, width as i32, height as i32)
    }
}

/// 面里放内容的那块当画布：直接画在交给系统的内存上，不另留一份再拷过去。4K 一份 31 MB，停着不动也占着。
struct Sheet<'a> {
    recorder: &'a mut Recorder,
    pixels: SheetPixels<'a>,
    fresh: &'a mut bool,
}

/// 画布的像素那一半，见 [`Sheet`]。
struct SheetPixels<'a> {
    surface: Surface<'a>,
    blur: &'a mut BlurBuffers,
    shades: &'a mut ShadowShades,
}

/// 整个面的像素，外框盖在内容边上。
struct Surface<'a> {
    pixels: &'a mut [u8],
    stride: u32,
    content: Rect,
    edge: &'a mut FrameEdge,
}

impl Surface<'_> {
    /// 从内容左上角起的像素。只准读写 `areas`（内容里的坐标）这几块：盖在上面的外框拿掉了，别处的还在。
    fn bared(&mut self, areas: &[Rect]) -> &mut [u8] {
        let Rect { x, y, .. } = self.content;
        for area in areas {
            let area = area.translate(x, y);
            self.edge.uncover(area, self.pixels, self.stride);
        }
        let first = y as usize * self.stride as usize + x as usize;
        &mut self.pixels[first * 4..]
    }
}

impl Rasterizer for SheetPixels<'_> {
    fn rasterize(&mut self, steps: &[Step], regions: &[Rect]) {
        self.shades.prepare(steps);
        let stride = self.surface.stride as i32;
        let pixels = self.surface.bared(regions);
        scene::rasterize(steps, pixels, stride, regions, self.blur);
    }
}

impl PaintTarget for Sheet<'_> {
    fn bounds(&self) -> Rect {
        let Rect { width, height, .. } = self.pixels.surface.content;
        Rect::new(0, 0, width, height)
    }

    fn fresh(&self) -> bool {
        *self.fresh
    }

    /// 缺的几块平台先补好了：CPU 上拷过来比重画便宜。
    fn missing(&self) -> &[Rect] {
        &[]
    }

    fn shift_pixels(&mut self, area: Rect, shift: Shift) -> Rect {
        let area = area.intersect(self.bounds());
        let stride = self.pixels.surface.stride as i32;
        shift_pixels(self.pixels.surface.bared(&[area]), stride, area, shift)
    }

    fn painting(&mut self) -> Painting<'_> {
        *self.fresh = false;
        let bounds = self.bounds();
        Painting::new(self.recorder, &mut self.pixels, bounds)
    }
}

#[cfg(test)]
#[path = "window_pixels_tests.rs"]
mod tests;
