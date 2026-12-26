//! 图片：第一次画时传上去，按图片的身份留着；图片没了（[`tondo::ImageWatch`]）跟着腾地方。小的（缩略图）
//! 放进几张共用的图集页（和字形的图集一样分块）：一张一张来的缩略图各开一张纹理，每张要零点几毫秒；放进
//! 页里只是拷一下，连着画的几张也并成一批。大的各自一张纹理。

use std::collections::{HashMap, HashSet};

use etagere::{size2, AllocId, AtlasAllocator};
use tondo::{Image, ImageWatch};

/// 一页的边长（一页 4 MB，放得下十几张缩略图；不够再开一页，新开一页的那一帧少卡一点）。
const PAGE: u32 = 1024;
/// 宽高都不超过这么大的放进页里；再大的放进去，一页放不了几张。
const SMALL: u32 = 512;

/// 一张图放在哪张纹理上（贴的时候换绑定组用，连着的同一张并成一批）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Home {
    /// 第几页。
    Page(usize),
    /// 自己一张，按图片的身份认。
    Own(usize),
}

struct Uploaded {
    watch: ImageWatch,
    home: Home,
    /// 在纹理里的左上角。
    at: (i32, i32),
    /// 在页里占的那块，图片没了还回去。
    allocation: Option<AllocId>,
}

struct Page {
    group: wgpu::BindGroup,
    texture: wgpu::Texture,
    allocator: AtlasAllocator,
}

#[derive(Default)]
pub(crate) struct Images {
    uploaded: HashMap<usize, Uploaded>,
    /// 空了的页收掉、留个空位：号不变，已经传好的图还认得自己在哪页。
    pages: Vec<Option<Page>>,
    own: HashMap<usize, wgpu::BindGroup>,
    /// 画的时候才缩的（[`Self::upload_source`]）：这一帧画了哪些、上一帧画了哪些。
    sources: HashSet<usize>,
    last_sources: HashSet<usize>,
}

impl Images {
    /// 把 `image` 传上去（传过的、这个身份还是这张图的不再传），返回它在哪张纹理上、左上角在哪。比显卡
    /// 允许的最大纹理还大的传不了，没有。
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        image: &Image,
    ) -> Option<(Home, (i32, i32))> {
        let identity = image.identity();
        if let Some(uploaded) = self.uploaded.get(&identity) {
            if uploaded.watch.sees(image) {
                return Some((uploaded.home, uploaded.at));
            }
            // 地址被一张新图重用了：旧的那块先还回去。
            self.release(identity);
        }
        let (width, height) = (image.width(), image.height());
        if !fits(device, image) {
            tracing::warn!(
                width,
                height,
                "image is larger than the GPU allows; not drawn"
            );
            return None;
        }
        let (home, at, allocation, texture) = match width <= SMALL && height <= SMALL {
            true => {
                let (page, allocation) = self.allocate(device, layout, (width, height));
                let at = allocation.rectangle.min;
                let texture = &self.pages[page].as_ref().expect("刚分到这页").texture;
                (
                    Home::Page(page),
                    (at.x, at.y),
                    Some(allocation.id),
                    texture.clone(),
                )
            }
            false => {
                let texture = image_texture(device, (width.max(1), height.max(1)));
                let view = texture.create_view(&Default::default());
                self.own.insert(identity, bind(device, layout, &view));
                (Home::Own(identity), (0, 0), None, texture)
            }
        };
        if width > 0 && height > 0 {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: at.0 as u32,
                        y: at.1 as u32,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                image.premultiplied_pixels(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.uploaded.insert(
            identity,
            Uploaded {
                watch: image.watch(),
                home,
                at,
                allocation,
            },
        );
        Some((home, at))
    }

    /// 把画的时候才缩的原图传上去。它比画出来的大得多、又只有飞着、缩放着的那几帧用，不画了就放掉
    /// （[`Self::release_idle_sources`]），不一直占着显存。比显卡允许的最大纹理还大的没有。
    pub(crate) fn upload_source(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        image: &Image,
    ) -> Option<(Home, (i32, i32))> {
        if !fits(device, image) {
            return None;
        }
        let uploaded = self.upload(device, queue, layout, image)?;
        self.sources.insert(image.identity());
        Some(uploaded)
    }

    /// 一帧交上去以后：上一帧还在缩着画、这一帧不画了的原图放掉。
    pub(crate) fn release_idle_sources(&mut self) {
        let now = std::mem::take(&mut self.sources);
        let last = std::mem::replace(&mut self.last_sources, now);
        for identity in last {
            if !self.last_sources.contains(&identity) {
                self.release(identity);
            }
        }
    }

    /// `home` 那张纹理的绑定组：这一帧传过、还没 [`Self::sweep`] 的才有。
    pub(crate) fn group(&self, home: Home) -> &wgpu::BindGroup {
        match home {
            Home::Page(page) => &self.pages[page].as_ref().expect("页上有图").group,
            Home::Own(identity) => &self.own[&identity],
        }
    }

    /// 图片已经没了的腾地方；页空了收掉。
    pub(crate) fn sweep(&mut self) {
        let dead: Vec<usize> = self
            .uploaded
            .iter()
            .filter(|(_, uploaded)| !uploaded.watch.is_alive())
            .map(|(identity, _)| *identity)
            .collect();
        for identity in dead {
            self.release(identity);
        }
    }

    fn release(&mut self, identity: usize) {
        let Some(uploaded) = self.uploaded.remove(&identity) else {
            return;
        };
        match (uploaded.home, uploaded.allocation) {
            (Home::Page(index), Some(allocation)) => {
                let slot = &mut self.pages[index];
                let page = slot.as_mut().expect("页上有这张图");
                page.allocator.deallocate(allocation);
                if page.allocator.is_empty() {
                    *slot = None;
                }
            }
            (Home::Own(identity), _) => {
                self.own.remove(&identity);
            }
            (Home::Page(_), None) => {}
        }
    }

    /// 在哪页上分一块 `size` 那么大的：哪页都放不下的另开一页（先用空位）。
    fn allocate(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        (width, height): (u32, u32),
    ) -> (usize, etagere::Allocation) {
        let wanted = size2(width.max(1) as i32, height.max(1) as i32);
        for (index, page) in self.pages.iter_mut().enumerate() {
            if let Some(allocation) = page
                .as_mut()
                .and_then(|page| page.allocator.allocate(wanted))
            {
                return (index, allocation);
            }
        }
        let texture = image_texture(device, (PAGE, PAGE));
        let view = texture.create_view(&Default::default());
        let mut page = Page {
            group: bind(device, layout, &view),
            texture,
            allocator: AtlasAllocator::new(size2(PAGE as i32, PAGE as i32)),
        };
        let allocation = page.allocator.allocate(wanted).expect("小图放得进空的一页");
        let index = match self.pages.iter().position(Option::is_none) {
            Some(index) => index,
            None => {
                self.pages.push(None);
                self.pages.len() - 1
            }
        };
        self.pages[index] = Some(page);
        (index, allocation)
    }
}

fn fits(device: &wgpu::Device, image: &Image) -> bool {
    image.width().max(image.height()) <= device.limits().max_texture_dimension_2d
}

/// 放图片的纹理：和 [`tondo::Image`] 的像素一样的字节顺序，原样传上去。
fn image_texture(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tondo image"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tondo image"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(view),
        }],
    })
}
