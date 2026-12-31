use smithay_client_toolkit::shm::slot::{Buffer, Slot, SlotPool};
use smithay_client_toolkit::shm::Shm;
use tondo::{Canvas, Damage, Decorated, PaintTarget, Rect, WindowPixels};
use wayland_client::protocol::{wl_shm, wl_surface::WlSurface};

/// 合成器同时压着三个缓冲区还没还时，这一帧先不交。
const MAX_BUFFERS: usize = 3;

/// 缓冲区一直是带透明通道的 ARGB8888：画布的字节顺序就是它（见 [`tondo::Canvas`]），每个合成器都得支持。
/// 不透明的窗口不换成不带透明通道的格式，靠不透明区域告诉合成器（它照样不和下面的东西混色）：有的合成器
/// 在面的大小不变时一直沿用第一次建的贴图、不看格式换没换，窗口从不透明换成透明以后还当不透明画，透明的
/// 地方成了黑底上预乘过的颜色。
const FORMAT: wl_shm::Format = wl_shm::Format::Argb8888;

/// CPU 画的窗口（弹出面）：直接画在交给合成器的共享内存上，不另留一份画面。
///
/// 合成器用完就还的一直是同一张。压着不还的换一张画，先从最新的那张把它缺的几块（它上次画过以后变了的）拷过来，
/// 合成器手里压着几张、各自旧到哪一帧都不影响正确性。
pub(crate) struct Presenter {
    shm: Shm,
    window: WindowPixels,
    /// 内容多大。
    size: (u32, u32),
    /// 换大小时旧大小的先留着，合成器还了就在原地换成新的大小；大小定下来以后由窗口丢掉。
    buffers: Vec<PresentBuffer>,
    /// 画好了还没交的。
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
    /// 最近一帧画在这张上。
    newest: bool,
    /// 比最新的那张缺哪几块。
    stale: Damage,
}

pub(crate) struct PresentError(pub(crate) String);

impl Presenter {
    pub(crate) fn new(shm: &Shm) -> Self {
        Self {
            shm: Shm::from(shm.wl_shm().clone()),
            window: WindowPixels::default(),
            size: (0, 0),
            buffers: Vec::new(),
            unsent: Damage::default(),
        }
    }

    /// 内容多大。
    pub(crate) fn bounds(&self) -> Rect {
        whole(self.size)
    }

    /// 内容换了大小，下一次 [`Self::begin`] 起按新的画。
    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
    }

    /// 有画好了没交出去的。
    pub(crate) fn has_unsent(&self) -> bool {
        !self.unsent.is_empty()
    }

    /// 还留着旧大小的。
    pub(crate) fn has_old_sizes(&self) -> bool {
        let size = self.window.surface_size();
        self.buffers.iter().any(|buffer| buffer.size != size)
    }

    pub(crate) fn drop_old_sizes(&mut self) {
        let size = self.window.surface_size();
        self.buffers.retain(|buffer| buffer.size == size);
    }

    /// 外框换了（建了新的、颜色变了）、面上别的变了：下一次重新盖外框，整面交。
    pub(crate) fn invalidate(&mut self) {
        self.window.change_frame();
        self.unsent.add(whole(self.window.surface_size()));
    }

    /// 要画一帧了，内容放在 `decorated` 里：挑一张没被压着的，把上一帧的画面补齐。几张都被压着是 `false`，过一会儿再画。
    pub(crate) fn begin(&mut self, decorated: Option<&Decorated>) -> Result<bool, PresentError> {
        if self.window.place(self.size, decorated) {
            self.buffers
                .iter_mut()
                .for_each(|buffer| buffer.newest = false);
        }
        let Some(index) = self.free_buffer()? else {
            return Ok(false);
        };
        let newest = self.buffers.iter().position(|buffer| buffer.newest);
        if let Some(newest) = newest.filter(|newest| *newest != index) {
            let [from, to] = self
                .buffers
                .get_disjoint_mut([newest, index])
                .expect("不是同一张");
            to.catch_up(from);
            from.newest = false;
        }
        let picked = &mut self.buffers[index];
        picked.newest = true;
        picked.stale.clear();
        Ok(true)
    }

    /// 在 [`Self::begin`] 挑好的那张上画。返回内容变了哪几块。
    pub(crate) fn paint(
        &mut self,
        decorated: Option<&Decorated>,
        paint: impl FnOnce(&mut dyn PaintTarget) -> Damage,
    ) -> Damage {
        let mut others = Vec::with_capacity(MAX_BUFFERS);
        let mut painted = None;
        for buffer in &mut self.buffers {
            match buffer.newest {
                true => painted = Some(buffer),
                false => others.push(buffer),
            }
        }
        let bytes = painted.expect("画以前先 begin").bytes();
        let mut damage = Damage::default();
        let changed = self.window.paint(bytes, decorated, |target| {
            damage = paint(target);
            damage.clone()
        });
        for buffer in others {
            buffer.stale.extend(&changed);
        }
        self.unsent.extend(&changed);
        damage
    }

    /// 画好的那张挂到 `surface` 上（还没提交）。
    pub(crate) fn present(&mut self, surface: &WlSurface) -> Result<(), PresentError> {
        let mut buffers = self.buffers.iter();
        let painted = buffers.find(|buffer| buffer.newest).expect("画过了");
        painted.buffer.attach_to(surface).map_err(shm_error)?;
        for rect in self.unsent.rects() {
            surface.damage_buffer(rect.x, rect.y, rect.width, rect.height);
        }
        self.unsent.clear();
        Ok(())
    }

    /// 一张画好的图（拖着走的那张）整个挂到 `surface` 上（还没提交）。
    pub(crate) fn show(
        &mut self,
        picture: &Canvas,
        surface: &WlSurface,
    ) -> Result<(), PresentError> {
        let size = (picture.width(), picture.height());
        let mut buffer = PresentBuffer::new(&self.shm, size)?;
        buffer.bytes().copy_from_slice(picture.pixels());
        buffer.buffer.attach_to(surface).map_err(shm_error)?;
        surface.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
        self.buffers.push(buffer);
        Ok(())
    }

    /// 一张没被合成器压着的、现在这个大小的，最新的那张还了就还用它。够多张了、都压着时没有。
    fn free_buffer(&mut self) -> Result<Option<usize>, PresentError> {
        let size = self.window.surface_size();
        let buffers = self.buffers.iter().enumerate();
        let ready = buffers.filter(|(_, buffer)| buffer.size == size && buffer.is_free());
        if let Some((index, _)) = ready.max_by_key(|(_, buffer)| buffer.newest) {
            return Ok(Some(index));
        }
        if let Some(index) = self.buffers.iter().position(PresentBuffer::is_free) {
            let spare = &mut self.buffers[index];
            match spare.suits(size) {
                true => spare.resize(size)?,
                false => *spare = PresentBuffer::new(&self.shm, size)?,
            }
            return Ok(Some(index));
        }
        let current = self.buffers.iter().filter(|buffer| buffer.size == size);
        if current.count() >= MAX_BUFFERS {
            return Ok(None);
        }
        self.buffers.push(PresentBuffer::new(&self.shm, size)?);
        Ok(Some(self.buffers.len() - 1))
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
            newest: false,
            stale: everything(size),
        })
    }

    /// 能往上画的像素：合成器没压着时才有。
    fn bytes(&mut self) -> &mut [u8] {
        let bytes = self.pool.canvas(&self.buffer);
        bytes.expect("只往没被压着的上面画")
    }

    /// 把缺的几块从最新的那张拷过来。那张合成器可能正读着，这里也只读。
    fn catch_up(&mut self, newest: &mut PresentBuffer) {
        let stride = self.size.0 as usize * 4;
        let bounds = whole(self.size);
        let source = newest.pool.raw_data_mut(&newest.slot);
        let target = self.pool.canvas(&self.buffer);
        let target = target.expect("挑的是没被压着的");
        for region in self.stale.rects() {
            let region = region.intersect(bounds);
            for y in region.y..region.bottom() {
                let start = y as usize * stride + region.x as usize * 4;
                let row = start..start + region.width as usize * 4;
                target[row.clone()].copy_from_slice(&source[row]);
            }
        }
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
        self.stale = everything(size);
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

fn whole((width, height): (u32, u32)) -> Rect {
    Rect::new(0, 0, width as i32, height as i32)
}

fn everything(size: (u32, u32)) -> Damage {
    let mut damage = Damage::default();
    damage.add(whole(size));
    damage
}

fn shm_error(error: impl std::error::Error) -> PresentError {
    PresentError(error.to_string())
}
