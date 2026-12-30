//! 图集：一张纹理按块分给各个蒙版（图标、字形），第一次用到时传上去；满了换一张两倍大的，到显卡允许的
//! 最大还满才整张清掉（[`Atlas::make_room`]），原来放的用到时重传。

use etagere::{size2, AtlasAllocator};
use rustc_hash::FxHashMap;
use tondo::MaskKey;

pub(crate) struct Atlas {
    texture: wgpu::Texture,
    pub(crate) group: wgpu::BindGroup,
    allocator: AtlasAllocator,
    /// 各个蒙版在图集里的左上角。
    places: FxHashMap<MaskKey, (i32, i32)>,
    format: wgpu::TextureFormat,
    side: u32,
}

impl Atlas {
    pub(crate) fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
        side: u32,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tondo atlas"),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tondo atlas"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Self {
            texture,
            group,
            allocator: AtlasAllocator::new(size2(side as i32, side as i32)),
            places: FxHashMap::default(),
            format,
            side,
        }
    }

    /// `key` 那个 `size` 大的蒙版（`data` 一行接一行）在图集里的左上角，没传过的这时传上去。放不下时是
    /// `None`：调用方先把用着这张的画完，再 [`Self::make_room`]。
    pub(crate) fn place(
        &mut self,
        queue: &wgpu::Queue,
        key: MaskKey,
        size: (u32, u32),
        data: &[u8],
    ) -> Option<(i32, i32)> {
        if let Some(place) = self.places.get(&key) {
            return Some(*place);
        }
        let allocation = self
            .allocator
            .allocate(size2(size.0 as i32, size.1 as i32))?;
        let place = (allocation.rectangle.min.x, allocation.rectangle.min.y);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: place.0 as u32,
                    y: place.1 as u32,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: self
                    .format
                    .block_copy_size(None)
                    .map(|bytes| size.0 * bytes),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
        self.places.insert(key, place);
        Some(place)
    }

    /// 满了时腾地方：没到 `max` 边长就换一张两倍大的（一屏要的字形多，换大的以后不再来回清），到顶了
    /// 整张清掉。原来放的都作废。
    pub(crate) fn make_room(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        max: u32,
    ) {
        if self.side * 2 <= max {
            *self = Self::new(device, layout, self.format, self.side * 2);
        } else {
            self.allocator.clear();
            self.places.clear();
        }
    }
}
