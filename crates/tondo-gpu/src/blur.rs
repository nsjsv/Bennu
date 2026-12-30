//! 背景模糊（毛玻璃）在显卡上：缩小进一张小纹理，在两张小纹理之间来回做六遍盒式模糊，再盖回画布。
//! 一遍一个实例、一个渲染遍，排在一帧的活里（[`crate::frame::Work::Blur`]），前面画的都画完了才读。

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use tondo::{BlurPlan, Rect, Shape, Wash};

use crate::canvas::{CanvasTexture, FORMAT};
use crate::layers::Layers;

/// 一遍交给着色器的样子（`blur.wgsl` 的 `Step`）。
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct BlurInstance {
    bounds: [f32; 4],
    target: [f32; 2],
    corner: [f32; 2],
    edges: [f32; 4],
    area: [i32; 4],
    params: [u32; 4],
    tint: [u32; 4],
    keep: u32,
    feather: f32,
}

const DOWNSAMPLE: u32 = 0;
const HORIZONTAL: u32 = 1;
const VERTICAL: u32 = 2;
const COMPOSITE: u32 = 3;

/// 横竖各三遍：来回倒六次，最后落回缩小时写的那张。
const BOX_PASSES: usize = 6;

/// 排好的一次模糊。
pub(crate) struct BlurWork {
    /// 底下的重新糊；没有就用上次糊好的。
    soften: Option<Soften>,
    /// 盖回去那一遍的实例从第几个起（`write` 里一块一个），读糊好的和画布原来的像素。
    composite: u32,
    read: wgpu::BindGroup,
    canvas: CanvasTexture,
    /// 要盖回去的那几块（纹理坐标）：先拷进 `under`，覆盖率不满的地方和它混。
    write: Vec<Rect>,
    under: wgpu::Texture,
}

/// 糊开的七遍：实例从第 `first` 个起，和每遍读写的纹理。
struct Soften {
    first: u32,
    front: wgpu::TextureView,
    back: wgpu::TextureView,
    /// 读画布、读 front、读 back。
    reads: [wgpu::BindGroup; 3],
}

/// 一块画布上糊好的（在 `front` 里）：缩小、来回模糊用的两张小纹理，糊的是纹理上的 `area`，缩小了几倍、缩完多大。
pub(crate) struct Glass {
    front: wgpu::TextureView,
    back: wgpu::TextureView,
    /// 两张小纹理多大：至少和缩完的一样大。
    room: (u32, u32),
    area: Rect,
    factor: u32,
    size: (u32, u32),
}

pub(crate) struct BlurPipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl BlurPipeline {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tondo blur"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("common.wgsl"), include_str!("blur.wgsl")).into(),
            ),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tondo blur"),
            entries: &[texture(0), texture(1)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tondo blur"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        const ATTRIBUTES: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
            0 => Float32x4,
            1 => Float32x2,
            2 => Float32x2,
            3 => Float32x4,
            4 => Sint32x4,
            5 => Uint32x4,
            6 => Uint32x4,
            7 => Uint32,
            8 => Float32,
        ];
        let instances = wgpu::VertexBufferLayout {
            array_stride: size_of::<BlurInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRIBUTES,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tondo blur"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_blur"),
                compilation_options: Default::default(),
                buffers: std::slice::from_ref(&instances),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_blur"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        Self { pipeline, layout }
    }

    /// 排一次模糊：`rect` 上圆角 `shape` 底下的，按 `plan` 糊开（`None` 是用这块画布上最近糊好的那一份）、按 `wash`
    /// 盖回去，只改、只取 `clip` 里的。各遍的实例加到 `instances` 后面，底下原来的像素拷进 `layers` 最外面那张。什么都
    /// 碰不到的没有。
    pub(crate) fn plan(
        &self,
        device: &wgpu::Device,
        (instances, layers): (&mut Vec<BlurInstance>, &mut Layers),
        canvas: &CanvasTexture,
        (rect, shape, plan): (Rect, Shape, Option<BlurPlan>),
        wash: Wash,
        clip: Rect,
    ) -> Option<BlurWork> {
        // 要读纹理，全按纹理的坐标算。
        let (dx, dy) = (canvas.content.x, canvas.content.y);
        let [rect, clip, hollow] =
            [rect, clip, wash.hollow].map(|area: Rect| area.translate(dx, dy));
        let write = rect.intersect(clip);
        if write.is_empty() {
            return None;
        }
        let write: Vec<Rect> = write.minus(hollow).collect();
        // 只补里面那块玻璃上的东西时，外面这一圈没有要盖的。
        if write.is_empty() && plan.is_none() {
            return None;
        }
        let mut kept = canvas.glass.lock().expect("画的时候不会出错");
        if let Some(plan) = plan {
            let area = rect.inset(-plan.reach).intersect(clip);
            *kept = Some(Glass::over(device, kept.take(), area, plan.factor as u32));
        }
        let glass = kept.as_ref().expect("这块画布上糊过");
        let (area, size) = (glass.area, glass.size);
        let pass = |bounds, target, kind, amount| BlurInstance {
            bounds,
            target,
            corner: [shape.extent, shape.exponent],
            edges: [
                shape.left + dx as f32,
                shape.top + dy as f32,
                shape.right + dx as f32,
                shape.bottom + dy as f32,
            ],
            area: [area.x, area.y, area.width, area.height],
            params: [kind, amount, size.0, size.1],
            // 画布的字节是 B、G、R、A，着色器读出来是 RGBA。
            tint: [2, 1, 0, 3].map(|channel| u32::from(wash.tint[channel])),
            keep: u32::from(wash.keep),
            feather: wash.feather,
        };
        let soften = plan.map(|plan| {
            let first = instances.len() as u32;
            let bounds = [0.0, 0.0, size.0 as f32, size.1 as f32];
            let room = [glass.room.0 as f32, glass.room.1 as f32];
            instances.push(pass(bounds, room, DOWNSAMPLE, glass.factor));
            for kind in [HORIZONTAL, VERTICAL] {
                for radius in plan.radii {
                    instances.push(pass(bounds, room, kind, radius as u32));
                }
            }
            Soften {
                first,
                reads: [&canvas.view, &glass.front, &glass.back]
                    .map(|source| self.read(device, source, source)),
                front: glass.front.clone(),
                back: glass.back.clone(),
            }
        });
        let canvas_size = canvas.texture.size();
        let composite = instances.len() as u32;
        instances.extend(write.iter().map(|strip| {
            pass(
                [
                    strip.x as f32,
                    strip.y as f32,
                    strip.right() as f32,
                    strip.bottom() as f32,
                ],
                [canvas_size.width as f32, canvas_size.height as f32],
                COMPOSITE,
                glass.factor,
            )
        }));
        let reach = write
            .iter()
            .fold(Rect::default(), |reach, strip| reach.union(*strip));
        let under = layers.texture(device, 1, (reach.right() as u32, reach.bottom() as u32));
        Some(BlurWork {
            soften,
            composite,
            read: self.read(
                device,
                &glass.front,
                &under.create_view(&Default::default()),
            ),
            canvas: canvas.clone(),
            write,
            under,
        })
    }

    fn read(
        &self,
        device: &wgpu::Device,
        source: &wgpu::TextureView,
        backdrop: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tondo blur"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(backdrop),
                },
            ],
        })
    }

    /// 把排好的几遍和中间的拷贝录进 `encoder`；实例在 `instances` 里。
    pub(crate) fn encode(
        &self,
        work: &BlurWork,
        encoder: &mut wgpu::CommandEncoder,
        instances: &wgpu::Buffer,
    ) {
        if let Some(soften) = &work.soften {
            let [canvas, front, back] = &soften.reads;
            let mut one = |target, read, index: u32| {
                let index = soften.first + index;
                self.draw(encoder, target, read, instances, index..index + 1);
            };
            one(&soften.front, canvas, 0);
            for index in 0..BOX_PASSES {
                let (target, read) = match index % 2 {
                    0 => (&soften.back, front),
                    _ => (&soften.front, back),
                };
                one(target, read, 1 + index as u32);
            }
        }
        for strip in &work.write {
            let corner = |texture| wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: strip.x as u32,
                    y: strip.y as u32,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            };
            encoder.copy_texture_to_texture(
                corner(&work.canvas.texture),
                corner(&work.under),
                wgpu::Extent3d {
                    width: strip.width as u32,
                    height: strip.height as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.draw(
            encoder,
            &work.canvas.view,
            &work.read,
            instances,
            work.composite..work.composite + work.write.len() as u32,
        );
    }

    /// 一遍：读 `read`、把 `steps` 那几个实例画到 `target` 上。
    fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        read: &wgpu::BindGroup,
        instances: &wgpu::Buffer,
        steps: Range<u32>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tondo blur"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, read, &[]);
        pass.set_vertex_buffer(0, instances.slice(..));
        pass.draw(0..4, steps);
    }
}

impl Glass {
    /// 糊画布上的 `area`，缩小 `factor` 倍：原来的两张小纹理够大就接着用，不够大时换大的（以后的模糊多半一样大）。
    fn over(device: &wgpu::Device, old: Option<Glass>, area: Rect, factor: u32) -> Self {
        let size = (
            (area.width as u32).div_ceil(factor),
            (area.height as u32).div_ceil(factor),
        );
        let (front, back, room) = match old {
            Some(old) if old.room.0 >= size.0 && old.room.1 >= size.1 => {
                (old.front, old.back, old.room)
            }
            old => {
                let old = old.map_or((1, 1), |old| old.room);
                let room = (size.0.max(old.0), size.1.max(old.1));
                (
                    small_texture(device, room),
                    small_texture(device, room),
                    room,
                )
            }
        };
        Self {
            front,
            back,
            room,
            area,
            factor,
            size,
        }
    }
}

fn small_texture(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("tondo blur"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}
