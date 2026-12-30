//! 按覆盖率算的图元（填色、圆角形状、一圈边、清空、圆、弧、折线、阴影）：每个一个实例，一批里同一条
//! 管线的连着一次画完。

use bytemuck::{Pod, Zeroable};
use tondo::{Color, Rect, Shape};

use crate::batches::Reach;

/// 一个方块类图元交给着色器的样子（`shapes.wgsl` 的 `Shape`）。
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ShapeInstance {
    bounds: [f32; 4],
    color: [f32; 4],
    outer: [f32; 4],
    inner: [f32; 4],
    corners: [f32; 4],
    kind: u32,
    /// 画到哪：画布坐标加上它（组装进那一层的哪一块，见 [`crate::layers`]）。
    offset: [f32; 2],
}

/// 整块填（清空、填色）、按形状盖、外框减内框、圆盘（圆环）、圆弧、折线、阴影（`shapes.wgsl` 里同样的号）。
const FILL: u32 = 0;
const SHAPE: u32 = 1;
const STROKE: u32 = 2;
const CIRCLE: u32 = 3;
const ARC: u32 = 4;
const POLYLINE: u32 = 5;
const SHADOW: u32 = 6;

impl ShapeInstance {
    /// 把 `rect` 整块填上 `color`，只画在 `clip` 里；碰不到的没有。
    pub(crate) fn fill(rect: Rect, clip: Rect, color: Color) -> Option<Self> {
        Self::new(rect.intersect(clip), color, FILL, [[0.0; 4]; 3])
    }

    pub(crate) fn shape(shape: &Shape, clip: Rect, color: Color) -> Option<Self> {
        let bounds = pixel_bounds(shape).intersect(clip);
        let corners = [shape.extent, shape.exponent, 0.0, 0.0];
        Self::new(bounds, color, SHAPE, [edges(shape), [0.0; 4], corners])
    }

    pub(crate) fn stroke(outer: &Shape, inner: &Shape, clip: Rect, color: Color) -> Option<Self> {
        let bounds = pixel_bounds(outer).intersect(clip);
        let corners = [outer.extent, outer.exponent, inner.extent, inner.exponent];
        Self::new(bounds, color, STROKE, [edges(outer), edges(inner), corners])
    }

    /// 半径 `outer` 的圆盘，有 `inner` 时挖掉里面。没有挖的按挖掉半径 −1 的算：覆盖率的式子在圆心
    /// 那儿也乘的是 1，和不挖一样。
    pub(crate) fn circle(
        center: (f32, f32),
        outer: f32,
        inner: Option<f32>,
        clip: Rect,
        color: Color,
    ) -> Option<Self> {
        let bounds = around(center, outer).intersect(clip);
        let circle = [center.0, center.1, outer, inner.unwrap_or(-1.0)];
        Self::new(bounds, color, CIRCLE, [circle, [0.0; 4], [0.0; 4]])
    }

    pub(crate) fn arc(
        center: (f32, f32),
        radius: f32,
        width: f32,
        angles: (f32, f32),
        clip: Rect,
        color: Color,
    ) -> Option<Self> {
        let half = width / 2.0;
        let bounds = around(center, radius + half).intersect(clip);
        let arc = [center.0, center.1, radius, half];
        Self::new(
            bounds,
            color,
            ARC,
            [arc, [angles.0, angles.1, 0.0, 0.0], [0.0; 4]],
        )
    }

    /// 一条折线，它的点在一帧的点里从第 `first` 个起（着色器从那串点里读）。
    pub(crate) fn polyline(
        first: usize,
        points: &[(f32, f32)],
        width: f32,
        clip: Rect,
        color: Color,
    ) -> Option<Self> {
        let half = width / 2.0;
        let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in points {
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x), bottom.max(y));
        }
        let bounds = Rect::from_edges(
            (left - half - 1.0).floor() as i32,
            (top - half - 1.0).floor() as i32,
            (right + half + 1.0).ceil() as i32,
            (bottom + half + 1.0).ceil() as i32,
        )
        .intersect(clip);
        // 第几个、几个按浮点数存（几千万以内都是准的），和别的参数挤在同一组里。
        let line = [first as f32, points.len() as f32, half, 0.0];
        Self::new(bounds, color, POLYLINE, [line, [0.0; 4], [0.0; 4]])
    }

    /// 圆角矩形 `shape`（角半径 `corner`）做 σ 为 `sigma` 的模糊的样子；`caster` 自己会盖住的不画。
    pub(crate) fn shadow(
        shape: Rect,
        corner: f32,
        sigma: f32,
        caster: &Shape,
        clip: Rect,
        color: Color,
    ) -> Option<Self> {
        let bounds = tondo::shadow_bounds(shape, sigma).intersect(clip);
        let edges_of = |rect: Rect| {
            [
                rect.x as f32,
                rect.y as f32,
                rect.right() as f32,
                rect.bottom() as f32,
            ]
        };
        let corners = [corner, sigma, caster.extent, caster.exponent];
        Self::new(
            bounds,
            color,
            SHADOW,
            [edges_of(shape), edges(caster), corners],
        )
    }

    fn new(
        bounds: Rect,
        color: Color,
        kind: u32,
        [outer, inner, corners]: [[f32; 4]; 3],
    ) -> Option<Self> {
        if bounds.is_empty() {
            return None;
        }
        Some(Self {
            bounds: [
                bounds.x as f32,
                bounds.y as f32,
                bounds.right() as f32,
                bounds.bottom() as f32,
            ],
            color: [color.r, color.g, color.b, color.a],
            outer,
            inner,
            corners,
            kind,
            offset: [0.0; 2],
        })
    }

    /// 挪到 `offset`（见 `offset` 字段）。
    pub(crate) fn moved(mut self, offset: [f32; 2]) -> Self {
        self.offset = offset;
        self
    }

    /// 画到目标上的哪一块：左、上、右、下。
    pub(crate) fn reach(&self) -> Reach {
        let [left, top, right, bottom] = self.bounds;
        let [x, y] = self.offset;
        [left + x, top + y, right + x, bottom + y]
    }
}

fn edges(shape: &Shape) -> [f32; 4] {
    [shape.left, shape.top, shape.right, shape.bottom]
}

/// 盖住形状的整像素范围。
fn pixel_bounds(shape: &Shape) -> Rect {
    Rect::from_edges(
        shape.left.floor() as i32,
        shape.top.floor() as i32,
        shape.right.ceil() as i32,
        shape.bottom.ceil() as i32,
    )
}

/// 形状中间盖满的那一块，和它四周（上、下、左、右）带着圆角、没盖满的边：换掉整块颜色时中间画一遍就够，要按覆盖率
/// 过渡的只有边上。
pub(crate) fn full_and_rims(shape: &Shape) -> (Rect, [Rect; 4]) {
    let outer = pixel_bounds(shape);
    let top = (shape.top + shape.extent).ceil() as i32;
    // 两头的圆角挨着时（胶囊）中间没有盖满的一块，上下两条边直接接上。
    let bottom = ((shape.bottom - shape.extent).floor() as i32).max(top);
    let (left, right) = (shape.left.ceil() as i32, shape.right.floor() as i32);
    let rims = [
        Rect::from_edges(outer.x, outer.y, outer.right(), top),
        Rect::from_edges(outer.x, bottom, outer.right(), outer.bottom()),
        Rect::from_edges(outer.x, top, left, bottom),
        Rect::from_edges(right, top, outer.right(), bottom),
    ];
    (Rect::from_edges(left, top, right, bottom), rims)
}

/// 盖住半径 `radius` 的圆的整像素范围，多留一圈给抗锯齿。
fn around(center: (f32, f32), radius: f32) -> Rect {
    Rect::from_edges(
        (center.0 - radius - 1.0).floor() as i32,
        (center.1 - radius - 1.0).floor() as i32,
        (center.0 + radius + 1.0).ceil() as i32,
        (center.1 + radius + 1.0).ceil() as i32,
    )
}

/// 这类图元的几条管线：混上去的（预乘透明度的「盖在上面」）、直接换掉的（清空）、按盖住多少擦掉的、加上去的。
pub(crate) struct ShapePipelines {
    pub(crate) blend: wgpu::RenderPipeline,
    pub(crate) replace: wgpu::RenderPipeline,
    pub(crate) erase: wgpu::RenderPipeline,
    pub(crate) add: wgpu::RenderPipeline,
    pub(crate) viewport: wgpu::BindGroupLayout,
    /// 折线的点（一帧里的连在一起）。
    pub(crate) points: wgpu::BindGroupLayout,
}

impl ShapePipelines {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tondo shapes"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("common.wgsl"), include_str!("shapes.wgsl")).into(),
            ),
        });
        // 一帧里画到几张纹理上，各自的视口排在同一个缓冲区里，画哪段时给偏移。
        let viewport = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tondo viewport"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(16),
                },
                count: None,
            }],
        });
        let points = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tondo polyline points"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tondo shapes"),
            bind_group_layouts: &[&viewport, &points],
            push_constant_ranges: &[],
        });
        const ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
            0 => Float32x4,
            1 => Float32x4,
            2 => Float32x4,
            3 => Float32x4,
            4 => Float32x4,
            5 => Uint32,
            6 => Float32x2,
        ];
        let instances = wgpu::VertexBufferLayout {
            array_stride: size_of::<ShapeInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRIBUTES,
        };
        let pipeline = |fragment, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("tondo shapes"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_shape"),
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
        let blending = |src_factor, dst_factor| {
            let component = wgpu::BlendComponent {
                src_factor,
                dst_factor,
                operation: wgpu::BlendOperation::Add,
            };
            Some(wgpu::BlendState {
                color: component,
                alpha: component,
            })
        };
        use wgpu::BlendFactor::{One, OneMinusSrcAlpha, Zero};
        Self {
            blend: pipeline(
                "fs_shape",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ),
            replace: pipeline("fs_clear", None),
            erase: pipeline("fs_shape", blending(Zero, OneMinusSrcAlpha)),
            add: pipeline("fs_shape", blending(One, One)),
            viewport,
            points,
        }
    }
}
