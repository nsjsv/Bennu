use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{CreatePoolError, Shm};
use tondo::{Backdrop, Canvas, Color, Damage, Frame, Rect};
use wayland_client::protocol::{wl_shm, wl_surface::WlSurface};

/// 合成器同时压着三个缓冲区还没还时，这一帧先不交。
const MAX_BUFFERS: usize = 3;

/// 把画布上变了的区域交给合成器。
///
/// 每个共享内存缓冲区记着自己还缺哪些区域（它上次被交出去以后画布上变过的地方），拿来用时
/// 只把这些区域从画布拷过去。合成器手里压着几个缓冲区、各自旧到哪一帧都不影响正确性。
pub(crate) struct Presenter {
    pool: SlotPool,
    format: wl_shm::Format,
    buffers: Vec<PresentBuffer>,
    size: (u32, u32),
    /// 交不出去的帧变了的区域，下一次交的时候一并告诉合成器。
    unsent: Damage,
}

struct PresentBuffer {
    buffer: Buffer,
    stale: Damage,
}

#[derive(Debug)]
pub(crate) enum PresentError {
    AllBuffersBusy,
    Shm(String),
}

impl Presenter {
    pub(crate) fn new(shm: &Shm) -> Result<Self, CreatePoolError> {
        Ok(Self {
            pool: SlotPool::new(4096, shm)?,
            // 真正的格式在第一次交画面前按合成器支持的定（见 `prepare`）：建这个对象时合成器
            // 还没把支持的格式发过来。
            format: wl_shm::Format::Argb8888,
            buffers: Vec::new(),
            size: (0, 0),
            unsent: Damage::default(),
        })
    }

    /// 每次交画面前按窗口底和合成器支持的格式选像素格式：半透明要带透明通道的。换了格式所有
    /// 像素的意思都变了，旧缓冲区作废、这一次整窗报变化。
    pub(crate) fn prepare(
        &mut self,
        backdrop: Backdrop,
        supported: &[wl_shm::Format],
        bounds: Rect,
    ) {
        let format = pick_format(supported, backdrop);
        if format != self.format {
            self.format = format;
            self.buffers.clear();
            self.unsent.add(bounds);
        }
    }

    /// 有之前没交出去的变化。
    pub(crate) fn has_unsent(&self) -> bool {
        !self.unsent.is_empty()
    }

    /// 外框换了（建了新的、颜色变了）：下一次所有缓冲区整面重拷、整面报变化。
    pub(crate) fn invalidate(&mut self) {
        let everything = Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32);
        for buffer in &mut self.buffers {
            buffer.stale.add(everything);
        }
        self.unsent.add(everything);
    }

    /// 交一帧。有外框时表面比画布大一圈，画布放在外框里面，`frame` 里画布坐标的变化区域都
    /// 换成表面坐标。
    pub(crate) fn present(
        &mut self,
        canvas: &Canvas,
        frame: &Damage,
        surface: &WlSurface,
        decoration: Option<Decorated>,
    ) -> Result<(), PresentError> {
        let (size, origin) = match &decoration {
            Some(decorated) => {
                let size = decorated.frame.surface_size();
                let content = decorated.frame.content();
                ((size.width, size.height), (content.x, content.y))
            }
            None => ((canvas.width(), canvas.height()), (0, 0)),
        };
        let bounds = Rect::new(0, 0, size.0 as i32, size.1 as i32);
        if size != self.size {
            self.buffers.clear();
            self.size = size;
            self.unsent.add(bounds);
        }
        for rect in frame.rects() {
            let moved = rect.translate(origin.0, origin.1);
            for buffer in &mut self.buffers {
                buffer.stale.add(moved);
            }
            self.unsent.add(moved);
        }
        let index = self.free_buffer(bounds)?;
        let target = &mut self.buffers[index];
        let bytes = self
            .pool
            .canvas(&target.buffer)
            .ok_or(PresentError::AllBuffersBusy)?;
        let swap = swaps_red_and_blue(self.format);
        for region in target.stale.rects() {
            let region = region.intersect(bounds);
            match &decoration {
                Some(decorated) => decorated.compose(canvas, region, bytes),
                None => copy_region(canvas, region, bytes),
            }
            if swap {
                swap_red_and_blue(bytes, size.0 as usize, region);
            }
        }
        target.stale.clear();
        target
            .buffer
            .attach_to(surface)
            .map_err(|error| PresentError::Shm(error.to_string()))?;
        for rect in self.unsent.rects() {
            surface.damage_buffer(rect.x, rect.y, rect.width, rect.height);
        }
        self.unsent.clear();
        Ok(())
    }

    fn free_buffer(&mut self, bounds: Rect) -> Result<usize, PresentError> {
        let pool = &mut self.pool;
        if let Some(index) = self
            .buffers
            .iter()
            .position(|buffer| pool.canvas(&buffer.buffer).is_some())
        {
            return Ok(index);
        }
        if self.buffers.len() >= MAX_BUFFERS {
            return Err(PresentError::AllBuffersBusy);
        }
        let (width, height) = (bounds.width, bounds.height);
        let (buffer, _) = self
            .pool
            .create_buffer(width, height, width * 4, self.format)
            .map_err(|error| PresentError::Shm(error.to_string()))?;
        let mut stale = Damage::default();
        stale.add(bounds);
        self.buffers.push(PresentBuffer { buffer, stale });
        Ok(self.buffers.len() - 1)
    }
}

/// 画布是 RGBA。合成器支持同样字节顺序的格式就直接拷，否则逐像素换红蓝。不透明时用不带
/// 透明通道的格式，合成器不必和下面的东西混色；半透明只能用带透明通道的。
fn pick_format(supported: &[wl_shm::Format], backdrop: Backdrop) -> wl_shm::Format {
    let preferred: &[wl_shm::Format] = match backdrop {
        Backdrop::Opaque => &[
            wl_shm::Format::Xbgr8888,
            wl_shm::Format::Abgr8888,
            wl_shm::Format::Xrgb8888,
        ],
        Backdrop::Translucent | Backdrop::Blurred => &[wl_shm::Format::Abgr8888],
    };
    preferred
        .iter()
        .copied()
        .find(|format| supported.contains(format))
        .unwrap_or(wl_shm::Format::Argb8888)
}

fn swaps_red_and_blue(format: wl_shm::Format) -> bool {
    matches!(format, wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888)
}

/// 外框和它这一帧的颜色。
pub(crate) struct Decorated<'a> {
    pub(crate) frame: &'a Frame,
    pub(crate) border: Color,
    pub(crate) shadow: Color,
}

impl Decorated<'_> {
    /// 表面坐标 `region` 那块：内容外面只有阴影，内容里交给外框合成。
    fn compose(&self, canvas: &Canvas, region: Rect, target: &mut [u8]) {
        self.frame.compose_margins(region, target, self.shadow);
        let content = self.frame.content();
        let inside = region.intersect(content);
        if !inside.is_empty() {
            self.frame.compose(
                canvas,
                inside.translate(-content.x, -content.y),
                target,
                self.border,
                self.shadow,
            );
        }
    }
}

fn copy_region(canvas: &Canvas, region: Rect, target: &mut [u8]) {
    let stride = canvas.width() as usize * 4;
    let region = region.intersect(canvas.bounds());
    for y in region.y..region.bottom() {
        let start = y as usize * stride + region.x as usize * 4;
        let end = start + region.width as usize * 4;
        target[start..end].copy_from_slice(&canvas.pixels()[start..end]);
    }
}

fn swap_red_and_blue(target: &mut [u8], width: usize, region: Rect) {
    for y in region.y..region.bottom() {
        let start = (y as usize * width + region.x as usize) * 4;
        let end = start + region.width as usize * 4;
        for pixel in target[start..end].as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
}
