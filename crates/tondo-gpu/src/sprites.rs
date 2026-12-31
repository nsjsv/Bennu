//! 贴图类图元：单色蒙版、彩色字形从图集里取（[`crate::atlas`]），图片各有一张纹理（[`crate::images`]）。

use bytemuck::{Pod, Zeroable};
use tondo::{Color, Rect, Shape};

use crate::batches::Reach;

/// 一个贴图交给着色器的样子（`sprites.wgsl` 的 `Sprite`）。
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct SpriteInstance {
    bounds: [f32; 4],
    place: [f32; 4],
    color: [f32; 4],
    edges: [f32; 4],
    corner: [f32; 2],
    kind: u32,
    /// 画到哪：画布坐标加上它（组装进那一层的哪一块，见 [`crate::layers`]）。
    offset: [f32; 2],
}

const MASK: u32 = 0;
const COLOR_GLYPH: u32 = 1;
const IMAGE: u32 = 2;
const ROUNDED_IMAGE: u32 = 3;
const LAYER: u32 = 4;
const ROUNDED_LAYER: u32 = 5;
const TURNED_MASK: u32 = 6;
const IMAGE_REGION: u32 = 7;
const ROUNDED_IMAGE_REGION: u32 = 8;

impl SpriteInstance {
    /// 贴在 `frame` 的单色蒙版，绕 `frame` 的中心顺时针转 `turn`（弧度），按 `color` 盖，只画在 `clip` 里；
    /// 碰不到的没有。在图集里的位置随后 [`Self::at`] 给。
    pub(crate) fn mask(frame: Rect, turn: f32, clip: Rect, color: Color) -> Option<Self> {
        if turn == 0.0 {
            return Self::new(frame.intersect(clip), frame, color, MASK, None);
        }
        let (sin, cos) = turn.sin_cos();
        let bounds = frame.turned(turn).intersect(clip);
        let mut sprite = Self::new(bounds, frame, color, TURNED_MASK, None)?;
        sprite.edges = [frame.width as f32, frame.height as f32, cos, sin];
        Some(sprite)
    }

    /// 一行字里各个字形都一样的那部分：彩色的（表情）照原色画，别的按 `color` 盖。每个字再 [`Self::stand`]。
    pub(crate) fn ink(colored: bool, color: Color, offset: [f32; 2]) -> Self {
        Self {
            bounds: [0.0; 4],
            place: [0.0; 4],
            color: [color.r, color.g, color.b, color.a],
            edges: [0.0; 4],
            corner: [0.0, 2.0],
            kind: match colored {
                true => COLOR_GLYPH,
                false => MASK,
            },
            offset,
        }
    }

    /// 站到 `frame`，只露出 `shown`，像素在图集的 `at`。
    pub(crate) fn stand(&mut self, frame: Rect, shown: Rect, at: (i32, i32)) {
        self.bounds = [shown.x, shown.y, shown.right(), shown.bottom()].map(|edge| edge as f32);
        self.place = [frame.x, frame.y, at.0, at.1].map(|edge| edge as f32);
    }

    /// 从纹理（图集、图片那页）`at` 处开始取。
    pub(crate) fn at(mut self, at: (i32, i32)) -> Self {
        self.place[2] = at.0 as f32;
        self.place[3] = at.1 as f32;
        self
    }

    /// 组露出来的那块 `area`（已经和裁剪框交过），它在层上从 `at` 开始，按 `opacity` 贴回去；有 `rounded` 时只露出
    /// 那个圆角矩形里面。
    pub(crate) fn layer(area: Rect, at: (i32, i32), opacity: f32, rounded: Option<Shape>) -> Self {
        let color = Color::rgba(0.0, 0.0, 0.0, opacity);
        let kind = match rounded {
            Some(_) => ROUNDED_LAYER,
            None => LAYER,
        };
        Self::new(area, area, color, kind, rounded)
            .expect("露出来的组不会是空的")
            .at(at)
    }

    /// 左上角在 `origin`、`size` 那么大的图片，只露出 `frame` 里的，带 `rounded` 的圆角。
    pub(crate) fn image(
        origin: (i32, i32),
        size: (u32, u32),
        frame: Rect,
        rounded: Option<Shape>,
        clip: Rect,
    ) -> Option<Self> {
        let placed = Rect::new(origin.0, origin.1, size.0 as i32, size.1 as i32);
        let bounds = placed.intersect(frame).intersect(clip);
        let kind = match rounded {
            Some(_) => ROUNDED_IMAGE,
            None => IMAGE,
        };
        Self::new(bounds, placed, Color::TRANSPARENT, kind, rounded)
    }

    /// `size` 那么大、放在纹理 `at` 处的图片，它的 `region` 画成 `rect` 那么大（[`tondo::Primitive::ImageRegion`]）。
    pub(crate) fn image_region(
        (at, size): ((i32, i32), (u32, u32)),
        region: [f64; 4],
        rect: Rect,
        frame: Rect,
        rounded: Option<Shape>,
        clip: Rect,
    ) -> Option<Self> {
        let kind = match rounded {
            Some(_) => ROUNDED_IMAGE_REGION,
            None => IMAGE_REGION,
        };
        let bounds = rect.intersect(frame).intersect(clip);
        let mut sprite = Self::new(bounds, rect, Color::TRANSPARENT, kind, rounded)?;
        let [left, top, width, height] = region;
        let step = (
            width / f64::from(rect.width),
            height / f64::from(rect.height),
        );
        sprite.place = [
            at.0 as f32,
            at.1 as f32,
            at.0 as f32 + size.0 as f32,
            at.1 as f32 + size.1 as f32,
        ];
        sprite.color = [
            (f64::from(at.0) + left - f64::from(rect.x) * step.0) as f32,
            (f64::from(at.1) + top - f64::from(rect.y) * step.1) as f32,
            step.0 as f32,
            step.1 as f32,
        ];
        Some(sprite)
    }

    fn new(
        bounds: Rect,
        placed: Rect,
        color: Color,
        kind: u32,
        rounded: Option<Shape>,
    ) -> Option<Self> {
        if bounds.is_empty() {
            return None;
        }
        let (edges, corner) = rounded.map_or(([0.0; 4], [0.0, 2.0]), |shape| {
            (
                [shape.left, shape.top, shape.right, shape.bottom],
                [shape.extent, shape.exponent],
            )
        });
        Some(Self {
            bounds: [
                bounds.x as f32,
                bounds.y as f32,
                bounds.right() as f32,
                bounds.bottom() as f32,
            ],
            place: [placed.x as f32, placed.y as f32, 0.0, 0.0],
            color: [color.r, color.g, color.b, color.a],
            edges,
            corner,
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

/// 贴图的管线：混上去（预乘透明度）。纹理每批换一个绑定组。
pub(crate) struct SpritePipeline {
    pub(crate) pipeline: wgpu::RenderPipeline,
    pub(crate) texture: wgpu::BindGroupLayout,
}

impl SpritePipeline {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        viewport: &wgpu::BindGroupLayout,
    ) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tondo sprites"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("common.wgsl"), include_str!("sprites.wgsl")).into(),
            ),
        });
        let texture = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tondo sprite texture"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tondo sprites"),
            bind_group_layouts: &[viewport, &texture],
            push_constant_ranges: &[],
        });
        const ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
            0 => Float32x4,
            1 => Float32x4,
            2 => Float32x4,
            3 => Float32x4,
            4 => Float32x2,
            5 => Uint32,
            6 => Float32x2,
        ];
        let instances = wgpu::VertexBufferLayout {
            array_stride: size_of::<SpriteInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRIBUTES,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tondo sprites"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_sprite"),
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
                entry_point: Some("fs_sprite"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        Self { pipeline, texture }
    }
}
