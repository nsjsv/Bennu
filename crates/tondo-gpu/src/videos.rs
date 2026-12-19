//! 视频画面：YUV 两层原样传上去，一遍渲染在显卡上换成屏幕颜色、缩到要画的大小，画进一张输出纹理；之后和
//! 普通图片一样贴（[`crate::frame::Pass::Video`]），裁剪、组、圆角都照旧。CPU 一个像素都不转。
//!
//! 每帧一组纹理，按帧的身份认（同一帧画几遍只传一遍、转一遍）；帧没了（[`tondo::video::VideoWatch`]）纹理收进
//! 备用里，同样大小的下一帧接着用：放视频时一秒几十帧，不每帧新建纹理。

use std::collections::HashMap;

use tondo::video::{SampleDepth, VideoWatch};
use tondo::VideoFrame;

/// 着色器参数的字节数：六个 vec4（见 `video.wgsl` 的 `Params`）。
const PARAMS_BYTES: usize = 6 * 16;
/// 缩小显示时每轴最多取几点：停靠栏里放 4K 也够（约 5 倍缩小）。
const MAX_TAPS_PER_AXIS: f32 = 4.0;
/// 帧没了以后留几组纹理备用（放视频时上一帧刚没、下一帧就来）。
const SPARE_SLOTS: usize = 2;

pub(crate) struct VideoPipeline {
    pipeline: wgpu::RenderPipeline,
    input: wgpu::BindGroupLayout,
}

impl VideoPipeline {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tondo video"),
            source: wgpu::ShaderSource::Wgsl(include_str!("video.wgsl").into()),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let input = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tondo video input"),
            entries: &[
                texture(0),
                texture(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(PARAMS_BYTES as u64),
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tondo video"),
            bind_group_layouts: &[&input],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tondo video"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        Self { pipeline, input }
    }
}

/// 一组纹理：装着一帧的两层和参数，转好的那张按要画的大小。
struct Slot {
    width: u32,
    height: u32,
    depth: SampleDepth,
    luma: wgpu::Texture,
    chroma: wgpu::Texture,
    params: wgpu::Buffer,
    input: wgpu::BindGroup,
    /// 转好的那张、贴它用的绑定组，按多大转的。
    output: Option<Output>,
}

struct Output {
    size: (u32, u32),
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
}

struct Entry {
    watch: VideoWatch,
    slot: Slot,
}

/// 一遍转换：把第 `identity` 帧转进它的输出纹理（这一帧里要画它之前做）。
pub(crate) struct VideoWork {
    identity: usize,
}

#[derive(Default)]
pub(crate) struct Videos {
    entries: HashMap<usize, Entry>,
    spare: Vec<Slot>,
}

impl Videos {
    /// 没了的帧的纹理收进备用。
    pub(crate) fn sweep(&mut self) {
        let dead: Vec<usize> = self
            .entries
            .iter()
            .filter(|(_, entry)| !entry.watch.is_alive())
            .map(|(identity, _)| *identity)
            .collect();
        for identity in dead {
            let entry = self.entries.remove(&identity).expect("刚列出来的");
            if self.spare.len() < SPARE_SLOTS {
                self.spare.push(entry.slot);
            }
        }
    }

    /// 要按 `size`（物理像素）画 `video`：两层没传过的传上去；这么大的还没转过的返回一遍转换，要在贴它之前做。
    /// 比显卡允许的最大纹理还大的画不了，`Err` 里是显卡允许的最大边长。
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (pipeline, sprite_texture): (&VideoPipeline, &wgpu::BindGroupLayout),
        video: &VideoFrame,
        size: (u32, u32),
    ) -> Result<Option<VideoWork>, u32> {
        let max = device.limits().max_texture_dimension_2d;
        let widest = video.width().max(video.height()).max(size.0).max(size.1);
        if widest > max {
            return Err(max);
        }
        let identity = video.identity();
        if !self.entries.contains_key(&identity) {
            let fits = |slot: &Slot| {
                (slot.width, slot.height, slot.depth)
                    == (video.width(), video.height(), video.depth())
            };
            let slot = match self.spare.iter().position(fits) {
                Some(at) => self.spare.swap_remove(at),
                None => Slot::new(device, pipeline, video),
            };
            upload(queue, &slot, video);
            self.entries.insert(
                identity,
                Entry {
                    watch: video.watch(),
                    slot: Slot {
                        output: None,
                        ..slot
                    },
                },
            );
        }
        let slot = &mut self.entries.get_mut(&identity).expect("刚放进去的").slot;
        if slot
            .output
            .as_ref()
            .is_some_and(|output| output.size == size)
        {
            return Ok(None);
        }
        write_params(queue, slot, video, size);
        slot.output = Some(Output::new(device, sprite_texture, size));
        Ok(Some(VideoWork { identity }))
    }

    /// 贴第 `identity` 帧转好的那张用的绑定组。
    pub(crate) fn group(&self, identity: usize) -> &wgpu::BindGroup {
        &self.entries[&identity]
            .slot
            .output
            .as_ref()
            .expect("贴之前转过")
            .group
    }

    pub(crate) fn encode(
        &self,
        pipeline: &VideoPipeline,
        work: &VideoWork,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let slot = &self.entries[&work.identity].slot;
        let output = slot.output.as_ref().expect("排转换时建好的");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tondo video"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &output.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &slot.input, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Slot {
    fn new(device: &wgpu::Device, pipeline: &VideoPipeline, video: &VideoFrame) -> Self {
        let (luma_format, chroma_format) = match video.depth() {
            SampleDepth::Eight => (wgpu::TextureFormat::R8Uint, wgpu::TextureFormat::Rg8Uint),
            SampleDepth::Sixteen => (wgpu::TextureFormat::R16Uint, wgpu::TextureFormat::Rg16Uint),
        };
        let texture = |label, width, height, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let (width, height) = (video.width(), video.height());
        let luma = texture("tondo video luma", width, height, luma_format);
        let chroma = texture("tondo video chroma", width / 2, height / 2, chroma_format);
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tondo video params"),
            size: PARAMS_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let input = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tondo video input"),
            layout: &pipeline.input,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &luma.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &chroma.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        Self {
            width,
            height,
            depth: video.depth(),
            luma,
            chroma,
            params,
            input,
            output: None,
        }
    }
}

impl Output {
    fn new(
        device: &wgpu::Device,
        sprite_texture: &wgpu::BindGroupLayout,
        size: (u32, u32),
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tondo video picture"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::canvas::FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tondo video picture"),
            layout: sprite_texture,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Self { size, view, group }
    }
}

fn upload(queue: &wgpu::Queue, slot: &Slot, video: &VideoFrame) {
    let bytes = video.depth().bytes() as u32;
    let plane = |texture: &wgpu::Texture, data: &[u8], width: u32, height: u32, row: u32| {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    };
    let (width, height) = (video.width(), video.height());
    plane(&slot.luma, video.luma_bytes(), width, height, width * bytes);
    // 色度一半宽、一半高，一个纹素两个采样（Cb、Cr）：一行的字节数和亮度一样。
    plane(
        &slot.chroma,
        video.chroma_bytes(),
        width / 2,
        height / 2,
        width * bytes,
    );
}

/// 着色器参数：颜色换算、亮度层多大、每轴取几点、一个输出像素盖住多少源纹素。
fn write_params(queue: &wgpu::Queue, slot: &Slot, video: &VideoFrame, size: (u32, u32)) {
    let color = video.color();
    let footprint = (
        video.width() as f32 / size.0 as f32,
        video.height() as f32 / size.1 as f32,
    );
    let taps = |covered: f32| covered.ceil().clamp(1.0, MAX_TAPS_PER_AXIS);
    let values: [[f32; 4]; 6] = [
        color.rows[0],
        color.rows[1],
        color.rows[2],
        color.modes,
        [
            video.width() as f32,
            video.height() as f32,
            taps(footprint.0),
            taps(footprint.1),
        ],
        [footprint.0, footprint.1, 0.0, 0.0],
    ];
    queue.write_buffer(&slot.params, 0, bytemuck::cast_slice(&values));
}
