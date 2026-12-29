use smithay_client_toolkit::shm::slot::{Buffer, Slot, SlotPool};
use smithay_client_toolkit::shm::Shm;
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
    shm: Shm,
    /// 换大小时旧大小的先留着，合成器还了就在原地换成新的大小；大小定下来以后由窗口丢掉。
    buffers: Vec<PresentBuffer>,
    size: (u32, u32),
    /// 交不出去的帧变了的区域，下一次交的时候一并告诉合成器。
    unsent: Damage,
}

/// 一张画面，自己一块内存。几张不挤在一个池子里：池子只会变大，换大小时旧的还没还就往后接着要，用过的页一直占着。
struct PresentBuffer {
    pool: SlotPool,
    slot: Slot,
    buffer: Buffer,
    size: (u32, u32),
    /// 这块内存用到过多少字节，用过的页一直占着。
    touched: usize,
    stale: Damage,
}

#[derive(Debug)]
pub(crate) enum PresentError {
    AllBuffersBusy,
    Shm(String),
}

impl Presenter {
    pub(crate) fn new(shm: &Shm) -> Self {
        Self {
            shm: Shm::from(shm.wl_shm().clone()),
            buffers: Vec::new(),
            size: (0, 0),
            unsent: Damage::default(),
        }
    }

    /// 有之前没交出去的变化。
    pub(crate) fn has_unsent(&self) -> bool {
        !self.unsent.is_empty()
    }

    /// 还留着旧大小的。
    pub(crate) fn has_old_sizes(&self) -> bool {
        self.buffers.iter().any(|buffer| buffer.size != self.size)
    }

    pub(crate) fn drop_old_sizes(&mut self) {
        self.buffers.retain(|buffer| buffer.size == self.size);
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
        let index = self.free_buffer()?;
        let target = &mut self.buffers[index];
        let bytes = target
            .pool
            .canvas(&target.buffer)
            .expect("刚挑出来的这张没有被压着");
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

    /// 一张没被合成器压着的、现在这个大小的。
    fn free_buffer(&mut self) -> Result<usize, PresentError> {
        let size = self.size;
        let ready = |buffer: &PresentBuffer| buffer.size == size && buffer.is_free();
        if let Some(index) = self.buffers.iter().position(ready) {
            return Ok(index);
        }
        if let Some(index) = self.buffers.iter().position(PresentBuffer::is_free) {
            let spare = &mut self.buffers[index];
            match spare.suits(size) {
                true => spare.resize(size)?,
                false => *spare = PresentBuffer::new(&self.shm, size)?,
            }
            return Ok(index);
        }
        let current = self.buffers.iter().filter(|buffer| buffer.size == size);
        if current.count() >= MAX_BUFFERS {
            return Err(PresentError::AllBuffersBusy);
        }
        self.buffers.push(PresentBuffer::new(&self.shm, size)?);
        Ok(self.buffers.len() - 1)
    }
}

impl PresentBuffer {
    fn new(shm: &Shm, size: (u32, u32)) -> Result<Self, PresentError> {
        // 多要一半，窗口慢慢拉大时不用每一帧换一块；没用到的页不占内存。
        let room = with_half_more(byte_len(size)).next_multiple_of(64);
        let mut pool = SlotPool::new(room, shm).map_err(shm_error)?;
        let slot = pool.new_slot(room).map_err(shm_error)?;
        Ok(Self {
            buffer: buffer_in(&mut pool, &slot, size)?,
            pool,
            slot,
            size,
            touched: byte_len(size),
            stale: whole(size),
        })
    }

    fn is_free(&self) -> bool {
        !self.slot.has_active_buffers()
    }

    /// 这块内存放得下 `size`，占着的也不比它要的多出一半以上。
    fn suits(&self, size: (u32, u32)) -> bool {
        let wanted = byte_len(size);
        wanted <= self.slot.len() && self.touched <= with_half_more(wanted)
    }

    fn resize(&mut self, size: (u32, u32)) -> Result<(), PresentError> {
        self.buffer = buffer_in(&mut self.pool, &self.slot, size)?;
        self.size = size;
        self.touched = self.touched.max(byte_len(size));
        self.stale = whole(size);
        Ok(())
    }
}

fn buffer_in(pool: &mut SlotPool, slot: &Slot, size: (u32, u32)) -> Result<Buffer, PresentError> {
    let (width, height) = (size.0 as i32, size.1 as i32);
    pool.create_buffer_in(slot, width, height, width * 4, FORMAT)
        .map_err(shm_error)
}

fn byte_len((width, height): (u32, u32)) -> usize {
    width as usize * height as usize * 4
}

fn with_half_more(bytes: usize) -> usize {
    bytes + bytes / 2
}

fn whole((width, height): (u32, u32)) -> Damage {
    let mut damage = Damage::default();
    damage.add(Rect::new(0, 0, width as i32, height as i32));
    damage
}

fn shm_error(error: impl std::error::Error) -> PresentError {
    PresentError::Shm(error.to_string())
}
