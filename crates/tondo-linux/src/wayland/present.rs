use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{CreatePoolError, Shm};
use tondo::{Canvas, Damage, Rect};

use crate::decoration::Decorated;
use crate::pixels::copy_region;
use wayland_client::protocol::{wl_shm, wl_surface::WlSurface};

/// 合成器同时压着三个缓冲区还没还时，这一帧先不交。
const MAX_BUFFERS: usize = 3;

/// 缓冲区一直是带透明通道的 ARGB8888：画布的字节顺序就是它（见 [`tondo::Canvas`]），每个合成器都得支持。
/// 不透明的窗口不换成不带透明通道的格式，靠不透明区域告诉合成器（它照样不和下面的东西混色）：有的合成器
/// 在面的大小不变时一直沿用第一次建的贴图、不看格式换没换，窗口从不透明换成透明以后还当不透明画，透明的
/// 地方成了黑底上预乘过的颜色。
const FORMAT: wl_shm::Format = wl_shm::Format::Argb8888;

/// 把画布上变了的区域交给合成器。
///
/// 每个共享内存缓冲区记着自己还缺哪些区域（它上次被交出去以后画布上变过的地方），拿来用时
/// 只把这些区域从画布拷过去。合成器手里压着几个缓冲区、各自旧到哪一帧都不影响正确性。
pub(crate) struct Presenter {
    pool: SlotPool,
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
            buffers: Vec::new(),
            size: (0, 0),
            unsent: Damage::default(),
        })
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
        for region in target.stale.rects() {
            let region = region.intersect(bounds);
            match &decoration {
                Some(decorated) => decorated.compose(canvas, region, bytes),
                None => copy_region(canvas, region, bytes),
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
            .create_buffer(width, height, width * 4, FORMAT)
            .map_err(|error| PresentError::Shm(error.to_string()))?;
        let mut stale = Damage::default();
        stale.add(bounds);
        self.buffers.push(PresentBuffer { buffer, stale });
        Ok(self.buffers.len() - 1)
    }
}
