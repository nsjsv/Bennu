//! 窗口（弹出面）在显卡上的面：每帧把画布画到交换链的图上（有外框时连外框一起），交给合成器。交换链的
//! 图不留着上一帧，所以整面画（一个三角形，读画布拷过去）；只重画变了的块是在画布上做的（[`GpuCanvas`]）。

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use tondo::{Color, Frame, Rect, Shape};
use wgpu::rwh::{RawDisplayHandle, RawWindowHandle};

use crate::{GpuCanvas, GpuContext, GpuError};

/// 画布怎么放到面上。
pub enum Placement<'a> {
    /// 原样拷：面的左上角对着画布上的 `origin`（没有混合器的 X 上菜单只建菜单本身那块，面比画布小）。
    Plain { origin: (i32, i32) },
    /// 画布放在外框里：面比画布大一圈，外面画阴影、边上描边框、圆角外切掉。
    Framed {
        frame: &'a Frame,
        border: Color,
        shadow: Color,
    },
}

#[derive(Debug)]
pub enum PresentError {
    /// 这一帧交不了（合成器还压着交换链的图）：等一会儿再交。
    NotNow,
    /// 面坏了、显卡丢了：退回 CPU 画。
    Broken(String),
}

/// 画好、还没交出去的一帧：[`Self::present`] 交给合成器（Wayland 上这一下同时提交面）。
pub struct Rendered(wgpu::SurfaceTexture);

impl Rendered {
    pub fn present(self) {
        self.0.present();
    }
}

pub struct GpuSurface {
    context: Arc<GpuContext>,
    surface: wgpu::Surface<'static>,
    format: wgpu::TextureFormat,
    /// 现在按什么配的：大小、透明不透明变了要重配。
    config: Option<wgpu::SurfaceConfiguration>,
    look: wgpu::Buffer,
}

impl GpuSurface {
    /// 在窗口系统的面上建一个。
    ///
    /// # Safety
    ///
    /// `display`、`window` 是活着的窗口系统对象，在返回的面收掉以前一直有效。
    pub unsafe fn new(
        context: Arc<GpuContext>,
        display: RawDisplayHandle,
        window: RawWindowHandle,
    ) -> Result<Self, GpuError> {
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: display,
            raw_window_handle: window,
        };
        // 调用方保证两个对象活得比面长。
        let surface = unsafe { context.instance.create_surface_unsafe(target) }
            .map_err(|error| GpuError::Surface(error.to_string()))?;
        if !context.adapter.is_surface_supported(&surface) {
            return Err(GpuError::Surface("the GPU cannot present here".into()));
        }
        // 画布按 sRGB 的数值存（和 CPU 路一样在 sRGB 里混色），交出去也按数值拷，不要带 sRGB 换算的格式。
        let formats = surface.get_capabilities(&context.adapter).formats;
        let format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
        .into_iter()
        .find(|format| formats.contains(format))
        .ok_or_else(|| GpuError::Surface(format!("no plain 8-bit format in {formats:?}")))?;
        let look = context.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tondo frame look"),
            size: size_of::<Look>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            context,
            surface,
            format,
            config: None,
            look,
        })
    }

    /// 把 `canvas` 按 `placement` 画到 `size` 那么大的面上。`translucent`：面上有透明的地方（半透明的
    /// 窗口底、外框和菜单的阴影），合成器要按透明度混。
    pub fn render(
        &mut self,
        canvas: &GpuCanvas,
        size: (u32, u32),
        translucent: bool,
        placement: Placement,
    ) -> Result<Rendered, PresentError> {
        if self.context.is_lost() {
            return Err(PresentError::Broken("the GPU was lost".into()));
        }
        self.configure(size, translucent);
        let texture = match self.surface.get_current_texture() {
            Ok(texture) => texture,
            Err(wgpu::SurfaceError::Timeout) => return Err(PresentError::NotNow),
            // 面换了（合成器那边变了）：重配一次再要。
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                self.config = None;
                self.configure(size, translucent);
                self.surface
                    .get_current_texture()
                    .map_err(|_| PresentError::NotNow)?
            }
            Err(error) => return Err(PresentError::Broken(error.to_string())),
        };
        let look = Look::new(placement);
        self.context
            .queue
            .write_buffer(&self.look, 0, bytemuck::bytes_of(&look));
        let view = texture.texture.create_view(&Default::default());
        let mut renderer = self.context.renderer.lock().expect("画的时候不会出错");
        renderer.present(&view, self.format, &canvas.textures().view, &self.look);
        Ok(Rendered(texture))
    }

    fn configure(&mut self, (width, height): (u32, u32), translucent: bool) {
        let capabilities = self.surface.get_capabilities(&self.context.adapter);
        let wanted = match translucent {
            true => wgpu::CompositeAlphaMode::PreMultiplied,
            false => wgpu::CompositeAlphaMode::Opaque,
        };
        // 合成器不支持按透明度混时（没有混合器的 X）只能不透明：阴影那圈是黑的，和 CPU 路交的一样。
        let alpha_mode = match capabilities.alpha_modes.contains(&wanted) {
            true => wanted,
            false => capabilities.alpha_modes[0],
        };
        // 帧节奏由平台按合成器的帧回调定，交的时候不该卡住界面线程：有不等的就用不等的。
        let present_mode = match capabilities
            .present_modes
            .contains(&wgpu::PresentMode::Mailbox)
        {
            true => wgpu::PresentMode::Mailbox,
            false => wgpu::PresentMode::Fifo,
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: self.format,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: Vec::new(),
        };
        if self.config.as_ref() != Some(&config) {
            self.surface.configure(&self.context.device, &config);
            self.config = Some(config);
        }
    }
}

/// `present.wgsl` 的 `Look`。
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Look {
    content: [f32; 4],
    outer: [f32; 4],
    inner: [f32; 4],
    corners: [f32; 4],
    shadow_shape: [f32; 4],
    shadow: [f32; 4],
    border: [f32; 4],
    shade: [f32; 4],
}

impl Look {
    pub(crate) fn new(placement: Placement) -> Self {
        let (frame, border, shadow) = match placement {
            Placement::Plain { origin } => {
                let content = [-origin.0 as f32, -origin.1 as f32, 0.0, 0.0];
                return Self {
                    content,
                    ..Self::zeroed()
                };
            }
            Placement::Framed {
                frame,
                border,
                shadow,
            } => (frame, border, shadow),
        };
        let edges = |rect: Rect| {
            [
                rect.x as f32,
                rect.y as f32,
                rect.right() as f32,
                rect.bottom() as f32,
            ]
        };
        let shape_edges = |shape: &Shape| [shape.left, shape.top, shape.right, shape.bottom];
        let color = |color: Color| [color.r, color.g, color.b, color.a];
        let (outer, inner) = frame.outline();
        let (shadow_shape, corner, sigma) = frame.shadow();
        Self {
            content: edges(frame.content()),
            outer: shape_edges(&outer),
            inner: shape_edges(&inner),
            corners: [outer.extent, outer.exponent, inner.extent, inner.exponent],
            shadow_shape: edges(shadow_shape),
            shadow: [corner, sigma, 1.0, 0.0],
            border: color(border),
            shade: color(shadow),
        }
    }
}

/// 交画面用的管线，按面的格式各一条（几个窗口的面一般同一种）。
#[derive(Default)]
pub(crate) struct PresentPipelines {
    built: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    layout: Option<wgpu::BindGroupLayout>,
}

impl PresentPipelines {
    /// 把 `canvas` 按 `look` 画到 `target`（`format` 格式的交换链的图）上，交给显卡。
    pub(crate) fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        (canvas, look): (&wgpu::TextureView, &wgpu::Buffer),
    ) {
        let layout = self.layout(device).clone();
        let pipeline = self.pipeline(device, format);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tondo present"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(canvas),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: look.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tondo present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);
    }

    fn layout(&mut self, device: &wgpu::Device) -> &wgpu::BindGroupLayout {
        self.layout.get_or_insert_with(|| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("tondo present"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            })
        })
    }

    fn pipeline(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> &wgpu::RenderPipeline {
        if let Some(index) = self.built.iter().position(|(built, _)| *built == format) {
            return &self.built[index].1;
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tondo present"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("common.wgsl"), include_str!("present.wgsl")).into(),
            ),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tondo present"),
            bind_group_layouts: &[self.layout(device)],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tondo present"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_present"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_present"),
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
        self.built.push((format, pipeline));
        &self.built.last().expect("刚放进去").1
    }
}
