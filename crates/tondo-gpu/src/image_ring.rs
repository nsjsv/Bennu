//! 直接交给合成器的画布：几张图轮着画，画好的那张原样当窗口的画面，不经一张画布再整个拷一遍。每张记着自己缺哪几块
//! （上次画过它以后别的几张上变过的），轮到它时和这一帧变了的一起画（[`PaintTarget::missing`]）。

use std::sync::{Arc, Mutex};

use tondo::{Damage, PaintTarget, Painting, Rasterizer, Recorder, Rect, Shift, Step};

use crate::blur::Glass;
use crate::canvas::CanvasTexture;
use crate::present::Look;
use crate::sharing::{DmaBuf, SharedImage, Sharing};
use crate::{GpuContext, Placement};

/// 这么多张都被合成器压着、或者我们自己都还没画完时，这一帧先不画。
const MAX_IMAGES: usize = 4;

/// 一个窗口（弹出面）的几张图。`B` 是合成器那边的缓冲区，平台照导出的图建（[`Self::begin`]），收掉就是不要了。
pub struct ImageRing<B> {
    images: Images<B>,
    recorder: Recorder,
    /// 画布多大。
    size: (u32, u32),
    look: Option<Look>,
    /// 见 [`PaintTarget::fresh`]。
    fresh: bool,
}

/// 像素那一半。
struct Images<B> {
    context: Arc<GpuContext>,
    sharing: Arc<Sharing>,
    /// 合成器也认的排法。
    layouts: Vec<u64>,
    /// 外框的样子，显卡上的那一份。
    look: wgpu::Buffer,
    glass: Arc<Mutex<Option<Glass>>>,
    /// 现在这个大小的。
    images: Vec<Image<B>>,
    /// 换了大小以前的，合成器还压着。
    old: Vec<Image<B>>,
    /// 这一帧画在哪张上。
    current: usize,
    /// 这一帧的图拿不回来，画的不能交出去。
    broken: Option<String>,
}

struct Image<B> {
    shared: SharedImage,
    canvas: CanvasTexture,
    buffer: B,
    /// 合成器拿着。
    held: bool,
    /// 缺哪几块（图上的坐标，外框也算）。
    missing: Damage,
    /// 缺的里面属于画布的（画布坐标）。
    missing_content: Vec<Rect>,
    /// 这一帧在它上面画了哪几块（图上的坐标）。
    painted: Damage,
}

impl<B> ImageRing<B> {
    /// 合成器用的是设备号 `device` 的显卡、收 `offered` 这些排法。这块显卡给不了它能直接用的图时没有。
    pub fn new(context: &Arc<GpuContext>, device: u64, offered: &[u64]) -> Option<Self> {
        let sharing = context.sharing.as_ref()?;
        let layouts = sharing.layouts_shared_with(device, offered);
        (!layouts.is_empty()).then(|| Self {
            images: Images {
                context: Arc::clone(context),
                sharing: Arc::clone(sharing),
                layouts,
                look: Look::buffer(&context.device),
                glass: Arc::default(),
                images: Vec::new(),
                old: Vec::new(),
                current: 0,
                broken: None,
            },
            recorder: Recorder::default(),
            size: (0, 0),
            look: None,
            fresh: true,
        })
    }

    pub fn context(&self) -> &Arc<GpuContext> {
        &self.images.context
    }

    /// 画布换了大小，下一次 [`Self::begin`] 换新的图。
    pub fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
    }

    /// 要画一帧了：画布按 `placement` 放到 `surface` 那么大的面上，挑一张合成器没压着、我们自己也画完了的图，没有就再建一张
    /// （`attach` 建它在合成器那边的缓冲区）。已经够多张了是 `false`：过一会儿再画。
    pub fn begin(
        &mut self,
        surface: (u32, u32),
        placement: Placement,
        attach: impl FnOnce(&DmaBuf) -> B,
    ) -> Result<bool, String> {
        let images = &mut self.images;
        if images.context.is_lost() {
            return Err("the GPU was lost".into());
        }
        let content = match &placement {
            Placement::Plain { origin } => (-origin.0, -origin.1),
            Placement::Framed { frame, .. } => (frame.content().x, frame.content().y),
        };
        let bounds = Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32);
        let look = Look::new(placement, surface, bounds);
        images.old.retain(|image| image.held);
        if self.look != Some(look) {
            look.write(&images.context.queue, &images.look);
            self.look = Some(look);
            self.fresh = true;
            images.renew(surface);
        }
        let content = bounds.translate(content.0, content.1);
        let Some(index) = images.free(surface, content, attach)? else {
            return Ok(false);
        };
        let image = &mut images.images[index];
        image.missing_content.clear();
        let missing = image.missing.rects().iter().map(|rect| {
            let inside = rect.intersect(content);
            inside.translate(-content.x, -content.y)
        });
        image
            .missing_content
            .extend(missing.filter(|rect| !rect.is_empty()));
        images.current = index;
        Ok(true)
    }

    /// 画好的这张交给合成器：返回它的缓冲区，和面上变了的几块。`damage` 是画布上和上一帧比变了的。
    pub fn hand_over(&mut self, damage: &Damage) -> Result<(&B, Damage), String> {
        let look = self.look.expect("画以前先 begin");
        let images = &mut self.images;
        if let Some(why) = images.broken.take() {
            return Err(why);
        }
        let (size, content) = {
            let image = &images.images[images.current];
            (image.shared.dma_buf.size, image.canvas.content)
        };
        let mut changed = Damage::default();
        if std::mem::take(&mut self.fresh) {
            changed.add(whole(size));
        } else {
            for rect in damage.rects() {
                changed.add(rect.translate(content.x, content.y));
            }
        }
        for (index, image) in images.images.iter_mut().enumerate() {
            if index != images.current {
                image.missing.extend(&changed);
            }
        }
        let image = &mut images.images[images.current];
        // 画过的地方外框没了，要重新盖；缺的里面外框那一圈只在这里画。
        let mut bare = std::mem::take(&mut image.missing);
        bare.extend(&std::mem::take(&mut image.painted));
        let bare = bare.rects().iter().copied();
        let framed: Vec<Rect> = bare.filter(|region| look.frames(*region)).collect();
        let mut renderer = images.context.renderer.lock().expect("画的时候不会出错");
        renderer.hand_over(
            &mut image.shared,
            &image.canvas.view,
            (&images.look, &framed),
        )?;
        image.held = true;
        Ok((&image.buffer, changed))
    }

    /// 合成器还了 `returned` 认得的那个缓冲区。
    pub fn released(&mut self, returned: impl Fn(&B) -> bool) {
        let images = &mut self.images;
        let every = images.images.iter_mut().chain(&mut images.old);
        for image in every.filter(|image| returned(&image.buffer)) {
            image.held = false;
        }
    }

    /// 还留着换大小以前的。
    pub fn has_old_sizes(&self) -> bool {
        !self.images.old.is_empty()
    }

    pub fn drop_old_sizes(&mut self) {
        self.images.old.clear();
    }

    /// 当合成器的显卡读第 `index` 张要读到 `done`。
    #[cfg(test)]
    pub(crate) fn read_until(&self, index: usize, done: &std::os::fd::OwnedFd) {
        let read = crate::sharing::SYNC_READ;
        let dma_buf = &self.images.images[index].shared.dma_buf;
        dma_buf.used_until(done, read).expect("显卡好好的");
    }

    /// 刚画的这张的像素读回来（[`crate::GpuCanvas::read_pixels`]）：连外框，给测试用。
    #[cfg(test)]
    pub(crate) fn read_current(&mut self) -> Vec<u8> {
        let images = &mut self.images;
        images.context.finish();
        let image = &mut images.images[images.current];
        let mut renderer = images.context.renderer.lock().unwrap();
        let taken = image
            .shared
            .take_back(&images.context.queue, renderer.encoder());
        taken.expect("显卡好好的");
        drop(renderer);
        crate::canvas::read_texture(&images.context, &image.shared.texture)
    }
}

impl<B> PaintTarget for ImageRing<B> {
    fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.size.0 as i32, self.size.1 as i32)
    }

    /// 新建的、换了大小或外框的：每张都要从头画。
    fn fresh(&self) -> bool {
        self.fresh
    }

    fn missing(&self) -> &[Rect] {
        &self.images.images[self.images.current].missing_content
    }

    /// 上一帧的像素在另一张上，而且重画比拷过来省（见 [`crate::GpuCanvas`]）。
    fn shift_pixels(&mut self, area: Rect, _shift: Shift) -> Rect {
        area
    }

    fn painting(&mut self) -> Painting<'_> {
        let bounds = self.bounds();
        Painting::new(&mut self.recorder, &mut self.images, bounds)
    }
}

impl<B> Rasterizer for Images<B> {
    fn rasterize(&mut self, steps: &[Step], regions: &[Rect]) {
        let image = &mut self.images[self.current];
        let content = image.canvas.content;
        for region in regions {
            image.painted.add(region.translate(content.x, content.y));
        }
        let mut renderer = self.context.renderer.lock().expect("画的时候不会出错");
        let taken = image
            .shared
            .take_back(&self.context.queue, renderer.encoder());
        if let Err(why) = taken {
            self.broken = Some(why);
            return;
        }
        renderer.render(steps, &image.canvas);
    }
}

impl<B> Images<B> {
    /// 外框、大小变了：一样大的整张重画，不一样大的不要了，合成器还压着的等它还。
    fn renew(&mut self, surface: (u32, u32)) {
        for mut image in std::mem::take(&mut self.images) {
            if image.shared.dma_buf.size == surface {
                image.missing.add(whole(surface));
                self.images.push(image);
            } else if image.held {
                self.old.push(image);
            }
        }
    }

    /// 能往上画的一张：缺得最少的。没有就建一张，已经够多了是 `None`。
    fn free(
        &mut self,
        surface: (u32, u32),
        content: Rect,
        attach: impl FnOnce(&DmaBuf) -> B,
    ) -> Result<Option<usize>, String> {
        let area = |missing: &Damage| missing.rects().iter().map(Rect::area).sum::<i64>();
        let free = (0..self.images.len())
            .filter(|index| {
                let image = &self.images[*index];
                !image.held && image.shared.is_painted()
            })
            .min_by_key(|index| area(&self.images[*index].missing));
        if free.is_none() && self.images.len() >= MAX_IMAGES {
            return Ok(None);
        }
        let index = match free {
            Some(index) => index,
            None => {
                let device = &self.context.device;
                let shared = SharedImage::new(device, &self.sharing, surface, &self.layouts)?;
                let mut missing = Damage::default();
                missing.add(whole(surface));
                self.images.push(Image {
                    canvas: CanvasTexture {
                        view: shared.texture.create_view(&Default::default()),
                        texture: shared.texture.clone(),
                        content,
                        glass: Arc::clone(&self.glass),
                    },
                    buffer: attach(&shared.dma_buf),
                    shared,
                    held: false,
                    missing,
                    missing_content: Vec::new(),
                    painted: Damage::default(),
                });
                self.images.len() - 1
            }
        };
        self.images[index].canvas.content = content;
        Ok(Some(index))
    }
}

fn whole((width, height): (u32, u32)) -> Rect {
    Rect::new(0, 0, width as i32, height as i32)
}
