//! 背景模糊（毛玻璃）在显卡上：缩小进一张小纹理，在两张小纹理之间来回做六遍盒式模糊，再盖回画布。
//! 一遍一个实例、一个渲染遍，排在一帧的活里（[`crate::frame::Work::Blur`]），前面画的都画完了才读。

use bytemuck::{Pod, Zeroable};
use tondo::{BlurPlan, Rect, Shape};

use crate::canvas::{CanvasTextures, FORMAT};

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
}

const DOWNSAMPLE: u32 = 0;
const HORIZONTAL: u32 = 1;
const VERTICAL: u32 = 2;
const COMPOSITE: u32 = 3;

/// 横竖各三遍：来回倒六次，最后落回缩小时写的那张。
const BOX_PASSES: usize = 6;

/// 排好的一次模糊：八遍的实例从第 `first` 个起，和每遍读写的纹理。
pub(crate) struct BlurWork {
    first: u32,
    front: wgpu::TextureView,
    back: wgpu::TextureView,
    /// 读画布、读 front、读 back、盖回去时读 front 和画布原来的像素。
    reads: [wgpu::BindGroup; 4],
    canvas: CanvasTextures,
    /// 要盖回去的那块：先把画布上这块拷出来，覆盖率不满的地方和它混。
    write: Rect,
}

/// 缩小、来回模糊用的两张小纹理。
struct Small {
    front: wgpu::TextureView,
    back: wgpu::TextureView,
    size: (u32, u32),
}

pub(crate) struct BlurPipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    small: Option<Small>,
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
        const ATTRIBUTES: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
            0 => Float32x4,
            1 => Float32x2,
            2 => Float32x2,
            3 => Float32x4,
            4 => Sint32x4,
            5 => Uint32x4,
            6 => Uint32x4,
            7 => Uint32,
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
        Self {
            pipeline,
            layout,
            small: None,
        }
    }

    /// 排一次模糊：`rect` 上圆角 `shape` 底下的，按 `plan` 糊开、留下 `keep`/255 加上 `tint`，只改、只取 `clip` 里的。八遍的实例
    /// 加到 `instances` 后面。什么都碰不到的没有。
    pub(crate) fn plan(
        &mut self,
        device: &wgpu::Device,
        instances: &mut Vec<BlurInstance>,
        canvas: &CanvasTextures,
        (rect, shape, plan): (Rect, Shape, BlurPlan),
        (tint, keep): ([u8; 4], u8),
        clip: Rect,
    ) -> Option<BlurWork> {
        let write = rect.intersect(clip);
        if write.is_empty() {
            return None;
        }
        let area = rect.inset(-plan.reach).intersect(clip);
        let factor = plan.factor as i32;
        let size = (
            (area.width as u32).div_ceil(plan.factor as u32),
            (area.height as u32).div_ceil(plan.factor as u32),
        );
        let small = self.small(device, size);
        let small_bounds = [0.0, 0.0, size.0 as f32, size.1 as f32];
        let small_target = [small.size.0 as f32, small.size.1 as f32];
        let pass = |bounds, target, kind, amount| BlurInstance {
            bounds,
            target,
            corner: [shape.extent, shape.exponent],
            edges: [shape.left, shape.top, shape.right, shape.bottom],
            area: [area.x, area.y, area.width, area.height],
            params: [kind, amount, size.0, size.1],
            // 画布的字节是 B、G、R、A，着色器读出来是 RGBA。
            tint: [tint[2], tint[1], tint[0], tint[3]].map(u32::from),
            keep: u32::from(keep),
        };
        let first = instances.len() as u32;
        instances.push(pass(small_bounds, small_target, DOWNSAMPLE, factor as u32));
        for kind in [HORIZONTAL, VERTICAL] {
            for radius in plan.radii {
                instances.push(pass(small_bounds, small_target, kind, radius as u32));
            }
        }
        let canvas_size = canvas.texture.size();
        instances.push(pass(
            [
                write.x as f32,
                write.y as f32,
                write.right() as f32,
                write.bottom() as f32,
            ],
            [canvas_size.width as f32, canvas_size.height as f32],
            COMPOSITE,
            factor as u32,
        ));
        let scratch = canvas
            .scratch
            .create_view(&wgpu::TextureViewDescriptor::default());
        let read = |first: &wgpu::TextureView, second: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tondo blur"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(first),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(second),
                    },
                ],
            })
        };
        let small = self.small.as_ref().expect("上面刚备好");
        Some(BlurWork {
            first,
            reads: [
                read(&canvas.view, &canvas.view),
                read(&small.front, &small.front),
                read(&small.back, &small.back),
                read(&small.front, &scratch),
            ],
            front: small.front.clone(),
            back: small.back.clone(),
            canvas: canvas.clone(),
            write,
        })
    }

    /// 至少 `size` 那么大的两张小纹理，不够大时换大的（以后的模糊多半一样大）。
    fn small(&mut self, device: &wgpu::Device, size: (u32, u32)) -> &Small {
        let fits = self
            .small
            .as_ref()
            .is_some_and(|small| small.size.0 >= size.0 && small.size.1 >= size.1);
        if !fits {
            let old = self.small.as_ref().map_or((1, 1), |small| small.size);
            let size = (size.0.max(old.0), size.1.max(old.1));
            let texture = || {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("tondo blur"),
                        size: wgpu::Extent3d {
                            width: size.0,
                            height: size.1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&wgpu::TextureViewDescriptor::default())
            };
            self.small = Some(Small {
                front: texture(),
                back: texture(),
                size,
            });
        }
        self.small.as_ref().expect("上面刚备好")
    }

    /// 把排好的八遍和中间的拷贝录进 `encoder`；实例在 `instances` 里。
    pub(crate) fn encode(
        &self,
        work: &BlurWork,
        encoder: &mut wgpu::CommandEncoder,
        instances: &wgpu::Buffer,
    ) {
        let [canvas, front, back, composite] = &work.reads;
        let one = |encoder: &mut wgpu::CommandEncoder, target, read, index: u32| {
            self.draw_one(encoder, target, read, instances, work.first + index);
        };
        one(encoder, &work.front, canvas, 0);
        for index in 0..BOX_PASSES {
            let (target, read) = match index % 2 {
                0 => (&work.back, front),
                _ => (&work.front, back),
            };
            one(encoder, target, read, 1 + index as u32);
        }
        let write = work.write;
        let corner = |texture| wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: write.x as u32,
                y: write.y as u32,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        };
        encoder.copy_texture_to_texture(
            corner(&work.canvas.texture),
            corner(&work.canvas.scratch),
            wgpu::Extent3d {
                width: write.width as u32,
                height: write.height as u32,
                depth_or_array_layers: 1,
            },
        );
        one(encoder, &work.canvas.view, composite, 1 + BOX_PASSES as u32);
    }

    /// 一遍：读 `read`、画第 `index` 个实例到 `target` 上。
    fn draw_one(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        read: &wgpu::BindGroup,
        instances: &wgpu::Buffer,
        index: u32,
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
        pass.draw(0..4, index..index + 1);
    }
}
