//! 没最大化的窗口的外框：1px 边框，能透明的时候四角是圆的。
//!
//! iced 只能按矩形裁剪，贴着窗口角的东西（侧栏、预览黑底、终端面板……）都会把角画方，所以圆角不靠
//! 每个控件自己收，而是整窗画完以后用一个着色器把四个角擦成透明，同一帧告诉合成器四角不再不透明
//! （合成器在不透明区域里不混合，报错了角就是黑的）。擦不了的时候——软件渲染、表面不带 alpha、
//! 不是 Wayland 窗口——边框是直角的，不擦。

use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse;
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{Tree, Widget};
use iced::widget::shader::{self, Viewport};
use iced::{wgpu, window, Border, Color, Element, Length, Rectangle, Size, Theme};
use iced_renderer::fallback::Renderer as FallbackRenderer;
use iced_renderer::wgpu::primitive::Renderer as _;

use bennu_theme::metrics::CARD_RADIUS;
use bennu_theme::ui_colors;

/// 窗口圆角和卡片圆角一样；比合成器常见的裁角半径（8）大，合成器自己裁角时边框在裁剪线里面，不被切。
const WINDOW_RADIUS: f32 = CARD_RADIUS;
const BORDER_WIDTH: f32 = 1.0;
/// 着色器 `Corners` 是 4 个 f32。
const UNIFORM_BYTES: usize = 4 * 4;
/// 四个角各两个三角形。
const CORNER_VERTICES: u32 = 4 * 6;

pub(super) fn window_corners<'a, Message: 'a>(window: window::Id) -> Element<'a, Message> {
    Element::new(WindowCorners { window })
}

struct WindowCorners {
    window: window::Id,
}

impl<Message> Widget<Message, Theme, iced::Renderer> for WindowCorners {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let rounded = match renderer {
            FallbackRenderer::Primary(gpu) => {
                gpu.has_transparent_surface()
                    && iced_winit::wayland::can_mark_corners_transparent(self.window)
            }
            FallbackRenderer::Secondary(_) => false,
        };
        let radius = if rounded { WINDOW_RADIUS } else { 0.0 };
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                border: Border {
                    color: ui_colors(theme).outline,
                    width: BORDER_WIDTH,
                    radius: radius.into(),
                },
                ..renderer::Quad::default()
            },
            Color::TRANSPARENT,
        );
        if let (true, FallbackRenderer::Primary(gpu)) = (rounded, renderer) {
            gpu.draw_primitive(
                bounds,
                CornersPrimitive {
                    window: self.window,
                    radius,
                },
            );
        }
    }
}

#[derive(Debug, PartialEq)]
struct CornersPrimitive {
    window: window::Id,
    radius: f32,
}

impl shader::Primitive for CornersPrimitive {
    type Pipeline = CornersPipeline;

    fn prepare(
        &self,
        pipeline: &mut CornersPipeline,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        let scale = viewport.scale_factor();
        queue.write_buffer(
            &pipeline.uniforms,
            0,
            &uniform_bytes(bounds.size() * scale, self.radius * scale),
        );
        // 逻辑尺寸向下取整、角向上取整：报的不透明区只会比真的小，擦掉的像素不会被报成不透明。
        iced_winit::wayland::mark_corners_transparent(
            self.window,
            Size::new(bounds.width as u32, bounds.height as u32),
            self.radius.ceil() as u32,
        );
    }

    fn draw(&self, pipeline: &CornersPipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        render_pass.set_pipeline(&pipeline.render);
        render_pass.set_bind_group(0, &pipeline.bind_group, &[]);
        render_pass.draw(0..CORNER_VERTICES, 0..1);
        true
    }

    fn repeats(&self, previous: &Self) -> bool {
        self == previous
    }
}

fn uniform_bytes(size: Size, radius: f32) -> [u8; UNIFORM_BYTES] {
    let mut bytes = [0; UNIFORM_BYTES];
    for (chunk, value) in
        bytes
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([size.width, size.height, radius, 0.0])
    {
        *chunk = value.to_ne_bytes();
    }
    bytes
}

/// 所有窗口共用：各窗口 present 时依次 prepare、draw、提交，uniform 不会串。
struct CornersPipeline {
    render: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl shader::Pipeline for CornersPipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bennu_preview.window_corners.shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("window_corners.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bennu_preview.window_corners.layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(UNIFORM_BYTES as u64),
                },
                count: None,
            }],
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bennu_preview.window_corners.uniforms"),
            size: UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bennu_preview.window_corners.bind_group"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bennu_preview.window_corners.pipeline_layout"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        // 目标 × (1 − 圆外覆盖率)：颜色和 alpha 一起缩，预乘 alpha 的表面上就是擦成透明。
        let erase = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let render = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bennu_preview.window_corners.pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: erase,
                        alpha: erase,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        Self {
            render,
            uniforms,
            bind_group,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_compiles() {
        let source = include_str!("window_corners.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{error:?}"));
    }

    #[test]
    fn uniforms_follow_the_shader_field_order() {
        let bytes = uniform_bytes(Size::new(1180.0, 680.0), 12.0);
        let floats: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_ne_bytes(*chunk))
            .collect();
        assert_eq!(floats, [1180.0, 680.0, 12.0, 0.0]);
    }

    /// 同一个窗口、同样的圆角，两帧算没变（画面不变时才能不提交）；换了窗口或圆角就变了。
    #[test]
    fn the_same_corners_repeat() {
        use shader::Primitive as _;
        let window = window::Id::unique();
        let corners = |window, radius| CornersPrimitive { window, radius };
        assert!(corners(window, 12.0).repeats(&corners(window, 12.0)));
        assert!(!corners(window, 12.0).repeats(&corners(window, 8.0)));
        assert!(!corners(window, 12.0).repeats(&corners(window::Id::unique(), 12.0)));
    }
}
