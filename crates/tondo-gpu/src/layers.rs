//! 淡入淡出的组先画进去的层：和画布一样大。一批组各占层上一块（和图集一样分），一起画进去（一个渲染遍，
//! 各个实例挪到自己那块），再按先后贴回去；层上放不下了，等这一批贴完了再画下一批。一个组开一遍的话，淡入
//! 淡出时一帧几十个组，光交上去就要几毫秒；按原位放的话滑动着的组互相压着，还是一批只放得下一两个。
//!
//! 最外面一层的组画在画布旁边那张中转纹理上（挪像素、背景模糊也用它，谁用谁先写，用完就不管里面是什么），
//! 不另开；背景模糊要往里拷底下的像素，所以一批不跨过模糊。组里套的组（少见）一层深一张，一帧没用到就放掉。

use etagere::{size2, AtlasAllocator};
use tondo::{Primitive, Rect, Step};

use crate::canvas::CanvasTextures;

#[derive(Default)]
pub(crate) struct Layers {
    /// 第 2、3……层深的，至少和用过的画布一样大。
    deeper: Vec<wgpu::Texture>,
    used: bool,
}

/// 一批组画在哪：视图、贴回去时读它的绑定组、视口（纹理多大，原点就是画布的原点）。
pub(crate) struct Layer {
    pub(crate) view: wgpu::TextureView,
    pub(crate) group: wgpu::BindGroup,
    pub(crate) viewport: [f32; 4],
}

impl Layers {
    /// 新的一帧。上一帧没用到组里套的组时那几张放掉：只在动画那一会儿用，不留着占显存。
    pub(crate) fn reset(&mut self) {
        if !self.used {
            self.deeper.clear();
        }
        self.used = false;
    }

    /// 第 `depth` 层深（最外面的组是 1）的组画在哪。
    pub(crate) fn layer(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        depth: usize,
        canvas: &CanvasTextures,
    ) -> Layer {
        let texture = match depth {
            1 => canvas.scratch.clone(),
            _ => {
                self.used = true;
                let wanted = canvas.texture.size();
                let index = depth - 2;
                let fits = self.deeper.get(index).is_some_and(|texture| {
                    texture.width() >= wanted.width && texture.height() >= wanted.height
                });
                if !fits {
                    let have = self
                        .deeper
                        .get(index)
                        .map_or((0, 0), |texture| (texture.width(), texture.height()));
                    let size = (wanted.width.max(have.0), wanted.height.max(have.1));
                    let texture = deeper_layer(device, size);
                    match self.deeper.get_mut(index) {
                        Some(slot) => *slot = texture,
                        // 组一层层往里画，外面那层一定先有了。
                        None => self.deeper.push(texture),
                    }
                }
                self.deeper[index].clone()
            }
        };
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tondo layer"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        let viewport = [texture.width() as f32, texture.height() as f32, 0.0, 0.0];
        Layer {
            view,
            group,
            viewport,
        }
    }
}

fn deeper_layer(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tondo layer"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: crate::canvas::FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

/// `step` 是组、在 `bound` 里露得出来、不是全透明时：它露出来的那块、不透明度（按 1/255 一档取整，和
/// CPU 路一样）、组里的那几步。
pub(crate) fn shown(step: &Step, bound: Rect) -> Option<(Rect, f32, &[Step])> {
    let Some(Primitive::Group {
        area,
        opacity,
        steps,
        ..
    }) = step.primitive()
    else {
        return None;
    };
    let area = area.intersect(step.clip()).intersect(bound);
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5).floor() / 255.0;
    (!area.is_empty() && alpha > 0.0).then_some((area, alpha, steps))
}

/// 一个组在层上的哪一块：第几步、第几批、那块的左上角。
pub(crate) struct Placed {
    pub(crate) index: usize,
    pub(crate) round: usize,
    pub(crate) at: (i32, i32),
}

/// 把 `steps` 里露得出来的组按先后分批、各自在 `layer` 那么大的层上分一块：放不下的、模糊后面的另起一批。
pub(crate) fn place_groups(steps: &[Step], bound: Rect, layer: (u32, u32)) -> Vec<Placed> {
    let mut placed = Vec::new();
    let mut allocator: Option<AtlasAllocator> = None;
    let mut round = 0;
    for (index, step) in steps.iter().enumerate() {
        if let Some(Primitive::Blur { .. } | Primitive::BlurAgain { .. }) = step.primitive() {
            round += usize::from(allocator.take().is_some());
            continue;
        }
        let Some((area, _, _)) = shown(step, bound) else {
            continue;
        };
        let wanted = size2(area.width, area.height);
        let mut allocation = allocator.as_mut().and_then(|it| it.allocate(wanted));
        if allocation.is_none() {
            round += usize::from(allocator.is_some());
            let fresh =
                allocator.insert(AtlasAllocator::new(size2(layer.0 as i32, layer.1 as i32)));
            allocation = fresh.allocate(wanted);
        }
        // 组在画布里，空的层（和画布一样大）一定放得下。
        let at = allocation.expect("空的层放得下一个组").rectangle.min;
        placed.push(Placed {
            index,
            round,
            at: (at.x, at.y),
        });
    }
    placed
}
