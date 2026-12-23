use std::sync::{Arc, Mutex};

use tondo::{PaintTarget, Painting, Rasterizer, Recorder, Rect, Step};

use crate::blur::Glass;
use crate::GpuContext;

/// 画布像素的格式：和 CPU 画布（[`tondo::Canvas`]）一样的字节顺序、预乘、按 sRGB 的数值混（不在线性空间
/// 混），两边画出来一样。
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// 显卡上的画布：一张常驻纹理，和 CPU 的 [`tondo::Canvas`] 一个意思，只重画变了的几块，别的留着。
pub struct GpuCanvas {
    pixels: GpuPixels,
    recorder: Recorder,
    /// 见 [`PaintTarget::fresh`]。
    fresh: bool,
}

/// 画布的像素那一半：纹理。往上画的在显卡那儿（[`GpuContext`]），几个窗口共用。
struct GpuPixels {
    context: Arc<GpuContext>,
    size: (u32, u32),
    textures: CanvasTextures,
}

/// 画布的纹理、它的视图，和中转用的那张：同一张纹理里不能重叠着拷（挪像素），背景模糊要先把底下
/// 原来的像素拷出来。
#[derive(Clone)]
pub(crate) struct CanvasTextures {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    pub(crate) scratch: wgpu::Texture,
    /// 这块画布上最近糊好的那一份（[`tondo::Painter::blur_again`]），还没糊过是 `None`。
    pub(crate) glass: Arc<Mutex<Option<Glass>>>,
}

impl GpuCanvas {
    pub fn new(context: Arc<GpuContext>, width: u32, height: u32) -> Self {
        let textures = CanvasTextures::new(&context.device, width, height);
        let pixels = GpuPixels {
            context,
            size: (width, height),
            textures,
        };
        Self {
            pixels,
            recorder: Recorder::default(),
            fresh: true,
        }
    }

    /// 尺寸变了时内容作废（[`PaintTarget::fresh`]），调用方要整帧重画。
    pub fn resize(&mut self, width: u32, height: u32) {
        let pixels = &mut self.pixels;
        if (width, height) == pixels.size {
            return;
        }
        pixels.textures = CanvasTextures::new(&pixels.context.device, width, height);
        pixels.size = (width, height);
        self.fresh = true;
    }

    /// 画布的几张纹理（交给合成器时从这里读）。
    pub(crate) fn textures(&self) -> &CanvasTextures {
        &self.pixels.textures
    }

    /// 画布的像素读回来：预乘的，一行接一行（和 [`tondo::Canvas::pixels`] 一样排）。要等显卡画完，
    /// 只给测试、截图用。
    pub fn read_pixels(&self) -> Vec<u8> {
        read_texture(&self.pixels.context, &self.pixels.textures.texture)
    }
}

/// 把 `texture`（每个像素 4 字节）读回来，一行接一行。要等显卡画完。
pub(crate) fn read_texture(context: &GpuContext, texture: &wgpu::Texture) -> Vec<u8> {
    let (width, height) = (texture.width(), texture.height());
    let row = width as usize * 4;
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
    let device = &context.device;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tondo readback"),
        size: (padded * height as usize) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: None,
            },
        },
        extent(width, height),
    );
    context.queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("等显卡画完");
    let mapped = buffer.slice(..).get_mapped_range();
    mapped
        .chunks(padded)
        .flat_map(|line| &line[..row])
        .copied()
        .collect()
}

impl PaintTarget for GpuCanvas {
    fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.pixels.size.0 as i32, self.pixels.size.1 as i32)
    }

    fn fresh(&self) -> bool {
        self.fresh
    }

    fn shift_rows(&mut self, area: Rect, dy: i32) {
        let area = area.intersect(self.bounds());
        if area.is_empty() || dy == 0 || dy.abs() >= area.height {
            return;
        }
        let rows = area.height - dy.abs();
        let (from, to) = match dy > 0 {
            true => (area.y, area.y + dy),
            false => (area.y - dy, area.y),
        };
        let pixels = &self.pixels;
        let textures = &pixels.textures;
        let size = extent(area.width as u32, rows as u32);
        let mut encoder = pixels
            .context
            .device
            .create_command_encoder(&Default::default());
        encoder.copy_texture_to_texture(
            texel(&textures.texture, area.x, from),
            texel(&textures.scratch, area.x, from),
            size,
        );
        encoder.copy_texture_to_texture(
            texel(&textures.scratch, area.x, from),
            texel(&textures.texture, area.x, to),
            size,
        );
        pixels.context.queue.submit([encoder.finish()]);
    }

    fn painting(&mut self) -> Painting<'_> {
        let bounds = self.bounds();
        self.fresh = false;
        Painting::new(&mut self.recorder, &mut self.pixels, bounds)
    }
}

impl Rasterizer for GpuPixels {
    /// 每一步只画在它自己的裁剪框里（框都在要重画的那几块里面），按记下的先后画完就是那几块。
    fn rasterize(&mut self, steps: &[Step], _regions: &[Rect]) {
        let mut renderer = self.context.renderer.lock().expect("画的时候不会出错");
        renderer.render(steps, &self.textures);
    }
}

impl CanvasTextures {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = |label| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent(width.max(1), height.max(1)),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let canvas = texture("tondo canvas");
        Self {
            view: canvas.create_view(&Default::default()),
            texture: canvas,
            scratch: texture("tondo scratch"),
            glass: Arc::default(),
        }
    }
}

/// 纹理上 `(x, y)` 那一点（拷像素用）。
fn texel(texture: &wgpu::Texture, x: i32, y: i32) -> wgpu::TexelCopyTextureInfo<'_> {
    wgpu::TexelCopyTextureInfo {
        texture,
        mip_level: 0,
        origin: wgpu::Origin3d {
            x: x as u32,
            y: y as u32,
            z: 0,
        },
        aspect: wgpu::TextureAspect::All,
    }
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}
