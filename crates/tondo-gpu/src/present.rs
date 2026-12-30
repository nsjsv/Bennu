//! 窗口（弹出面）的外框，和经交换链交画面的面：每帧把画布画到交换链的图上（有外框时盖上外框），交给系统。交换链的
//! 图不留着上一帧，所以整面画（读画布拷过去）；只重画变了的块是在画布上做的（[`GpuCanvas`]）。

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use tondo::{Color, Frame, PaintTarget, Rect, Shape};
use wgpu::rwh::{RawDisplayHandle, RawWindowHandle};

use crate::canvas::FORMAT;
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
    /// 面支持什么。面换了才再问：问一次要和合成器来回好几趟，每帧都问占掉滚动时这一帧两成的 CPU。
    capabilities: wgpu::SurfaceCapabilities,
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
        let capabilities = surface.get_capabilities(&context.adapter);
        let formats = &capabilities.formats;
        let format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
        .into_iter()
        .find(|format| formats.contains(format))
        .ok_or_else(|| GpuError::Surface(format!("no plain 8-bit format in {formats:?}")))?;
        let look = Look::buffer(&context.device);
        Ok(Self {
            context,
            surface,
            capabilities,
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
                self.capabilities = self.surface.get_capabilities(&self.context.adapter);
                self.configure(size, translucent);
                self.surface
                    .get_current_texture()
                    .map_err(|_| PresentError::NotNow)?
            }
            Err(error) => return Err(PresentError::Broken(error.to_string())),
        };
        let look = Look::new(placement, size, canvas.bounds());
        look.write(&self.context.queue, &self.look);
        let view = texture.texture.create_view(&Default::default());
        let mut renderer = self.context.renderer.lock().expect("画的时候不会出错");
        renderer.present(&view, self.format, &canvas.texture().view, &self.look);
        Ok(Rendered(texture))
    }

    fn configure(&mut self, (width, height): (u32, u32), translucent: bool) {
        let capabilities = &self.capabilities;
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
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct Look {
    surface: [f32; 4],
    content: [f32; 4],
    middle: [f32; 4],
    outer: [f32; 4],
    inner: [f32; 4],
    corners: [f32; 4],
    shadow_shape: [f32; 4],
    shadow: [f32; 4],
    border: [f32; 4],
    shade: [f32; 4],
}

impl Look {
    /// 画布（`canvas` 那么大）按 `placement` 放到 `width`×`height` 的面上。
    pub(crate) fn new(placement: Placement, (width, height): (u32, u32), canvas: Rect) -> Self {
        let edges = |rect: Rect| {
            [
                rect.x as f32,
                rect.y as f32,
                rect.right() as f32,
                rect.bottom() as f32,
            ]
        };
        let surface = [width as f32, height as f32, 0.0, 0.0];
        let (frame, border, shadow) = match placement {
            Placement::Plain { origin } => {
                return Self {
                    surface,
                    content: edges(canvas.translate(-origin.0, -origin.1)),
                    middle: [0.0, 0.0, surface[0], surface[1]],
                    ..Self::zeroed()
                };
            }
            Placement::Framed {
                frame,
                border,
                shadow,
            } => (frame, border, shadow),
        };
        let shape_edges = |shape: &Shape| [shape.left, shape.top, shape.right, shape.bottom];
        let color = |color: Color| [color.r, color.g, color.b, color.a];
        let (outer, inner) = frame.outline();
        let (shadow_shape, corner, sigma) = frame.shadow();
        // 左右避开边框，上下避开圆角。矮得放不下两个圆角时上下在中间碰头，不叠着。
        let top = (outer.top + outer.extent)
            .max(inner.top + inner.extent)
            .ceil();
        let bottom = (outer.bottom - outer.extent)
            .min(inner.bottom - inner.extent)
            .floor()
            .max(top);
        Self {
            surface,
            content: edges(frame.content()),
            middle: [inner.left.ceil(), top, inner.right.floor(), bottom],
            outer: shape_edges(&outer),
            inner: shape_edges(&inner),
            corners: [outer.extent, outer.exponent, inner.extent, inner.exponent],
            shadow_shape: edges(shadow_shape),
            shadow: [corner, sigma, 0.0, 0.0],
            border: color(border),
            shade: color(shadow),
        }
    }

    pub(crate) fn buffer(device: &wgpu::Device) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tondo frame look"),
            size: size_of::<Self>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub(crate) fn write(&self, queue: &wgpu::Queue, buffer: &wgpu::Buffer) {
        queue.write_buffer(buffer, 0, bytemuck::bytes_of(self));
    }

    /// `region`（面上的）里有没有外框碰得到的。
    pub(crate) fn frames(&self, region: Rect) -> bool {
        let [left, top, right, bottom] = self.middle.map(|edge| edge as i32);
        !Rect::from_edges(left, top, right, bottom).contains_rect(region)
    }
}

/// 画外框、拷画布用的管线，按面的格式各一套（几个窗口的面一般同一种）。
pub(crate) struct PresentPipelines {
    layouts: Layouts,
    /// 直接画在图上的。
    canvas: PresentPipeline,
    /// 交换链的格式和画布不一样时用的。
    others: Vec<(wgpu::TextureFormat, PresentPipeline)>,
}

/// 两组绑定：外框的样子、要拷的画布。
struct Layouts {
    look: wgpu::BindGroupLayout,
    canvas: wgpu::BindGroupLayout,
}

struct PresentPipeline {
    content: wgpu::RenderPipeline,
    /// 盖外框分两步：留下内容的几成，再加上边框和阴影。
    keep: wgpu::RenderPipeline,
    add: wgpu::RenderPipeline,
}

impl PresentPipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layouts = Layouts::new(device);
        Self {
            canvas: PresentPipeline::new(device, &layouts, FORMAT),
            layouts,
            others: Vec::new(),
        }
    }

    /// 把 `canvas` 按 `look` 画到 `target`（`format` 格式的交换链的图）上，录进 `encoder`。
    pub(crate) fn draw(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        (canvas, look): (&wgpu::TextureView, &wgpu::Buffer),
    ) {
        let look = self.layouts.look(device, look);
        let canvas = self.layouts.canvas(device, canvas);
        let pipeline = self.pipeline(device, format);
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        let mut pass = begin(encoder, target, clear);
        pass.set_bind_group(0, &look, &[]);
        pass.set_bind_group(1, &canvas, &[]);
        pass.set_pipeline(&pipeline.content);
        pass.draw(0..4, 0..1);
        pipeline.frame(&mut pass);
    }

    /// 在 `target` 上画好的内容上盖外框，只盖 `regions`（面上的，互不重叠）里的：一个像素只能盖一遍。
    pub(crate) fn frame(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        look: &wgpu::Buffer,
        regions: &[Rect],
    ) {
        let look = self.layouts.look(device, look);
        let mut pass = begin(encoder, target, wgpu::LoadOp::Load);
        pass.set_bind_group(0, &look, &[]);
        for region in regions {
            pass.set_scissor_rect(
                region.x as u32,
                region.y as u32,
                region.width as u32,
                region.height as u32,
            );
            self.canvas.frame(&mut pass);
        }
    }

    fn pipeline(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> &PresentPipeline {
        if format == FORMAT {
            return &self.canvas;
        }
        let known = self.others.iter().position(|(other, _)| *other == format);
        let index = known.unwrap_or_else(|| {
            let pipeline = PresentPipeline::new(device, &self.layouts, format);
            self.others.push((format, pipeline));
            self.others.len() - 1
        });
        &self.others[index].1
    }
}

fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("tondo present"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    })
}

impl PresentPipeline {
    fn new(device: &wgpu::Device, layouts: &Layouts, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tondo present"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("common.wgsl"), include_str!("present.wgsl")).into(),
            ),
        });
        let blending = |added, kept| {
            let blend = wgpu::BlendComponent {
                src_factor: added,
                dst_factor: kept,
                operation: wgpu::BlendOperation::Add,
            };
            wgpu::BlendState {
                color: blend,
                alpha: blend,
            }
        };
        let pipeline = |vertex, fragment, groups: &[&wgpu::BindGroupLayout], blend| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("tondo present"),
                bind_group_layouts: groups,
                push_constant_ranges: &[],
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("tondo present"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview: None,
                cache: None,
            })
        };
        let framed = [&layouts.look];
        let keep = blending(wgpu::BlendFactor::Zero, wgpu::BlendFactor::OneMinusSrcAlpha);
        let add = blending(wgpu::BlendFactor::One, wgpu::BlendFactor::One);
        Self {
            content: pipeline(
                "vs_content",
                "fs_content",
                &[&layouts.look, &layouts.canvas],
                None,
            ),
            keep: pipeline("vs_around", "fs_keep", &framed, Some(keep)),
            add: pipeline("vs_around", "fs_add", &framed, Some(add)),
        }
    }

    fn frame(&self, pass: &mut wgpu::RenderPass<'_>) {
        for step in [&self.keep, &self.add] {
            pass.set_pipeline(step);
            pass.draw(0..4, 0..4);
        }
    }
}

impl Layouts {
    fn new(device: &wgpu::Device) -> Self {
        let one = |visibility, ty| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("tondo present"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility,
                    ty,
                    count: None,
                }],
            })
        };
        Self {
            look: one(
                wgpu::ShaderStages::VERTEX_FRAGMENT,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            canvas: one(
                wgpu::ShaderStages::FRAGMENT,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
        }
    }

    fn look(&self, device: &wgpu::Device, look: &wgpu::Buffer) -> wgpu::BindGroup {
        bind(device, &self.look, look.as_entire_binding())
    }

    fn canvas(&self, device: &wgpu::Device, canvas: &wgpu::TextureView) -> wgpu::BindGroup {
        bind(
            device,
            &self.canvas,
            wgpu::BindingResource::TextureView(canvas),
        )
    }
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resource: wgpu::BindingResource<'_>,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tondo present"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource,
        }],
    })
}
