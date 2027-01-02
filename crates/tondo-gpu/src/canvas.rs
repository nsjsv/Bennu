use std::sync::{Arc, Mutex};

use tondo::{PaintTarget, Painting, Rasterizer, Recorder, Rect, Shift, Step};

use crate::blur::Glass;
use crate::GpuContext;

/// 画布像素的格式：和 CPU 画布（[`tondo::Canvas`]）一样的字节顺序、预乘、按 sRGB 的数值混（不在线性空间
/// 混），两边画出来一样。
pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// 显卡上的画布：一张常驻纹理，和 CPU 的 [`tondo::Canvas`] 一个意思，只重画变了的几块，别的留着。画好了经交换链
/// 交（[`crate::GpuSurface`]）；能直接交给合成器时用 [`crate::ImageRing`]。
pub struct GpuCanvas {
    pixels: GpuPixels,
    recorder: Recorder,
    /// 见 [`PaintTarget::fresh`]。
    fresh: bool,
}

/// 画布的像素那一半：纹理。往上画的在显卡那儿（[`GpuContext`]），几个窗口共用。
struct GpuPixels {
    context: Arc<GpuContext>,
    texture: CanvasTexture,
}

/// 往上画的纹理，和画布在它上面占哪块。
#[derive(Clone)]
pub(crate) struct CanvasTexture {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    /// 画布在纹理上的位置：直接交给合成器的图四周还有一圈外框，别的铺满。
    pub(crate) content: Rect,
    /// 这块画布上最近糊好的那一份（[`tondo::Painter::blur_again`]），还没糊过是 `None`。
    pub(crate) glass: Arc<Mutex<Option<Glass>>>,
}

impl GpuCanvas {
    pub fn new(context: Arc<GpuContext>, width: u32, height: u32) -> Self {
        let texture = canvas_texture(&context.device, (width, height));
        Self {
            pixels: GpuPixels { context, texture },
            recorder: Recorder::default(),
            fresh: true,
        }
    }

    /// 尺寸变了时内容作废（[`PaintTarget::fresh`]），调用方要整帧重画。
    pub fn resize(&mut self, width: u32, height: u32) {
        let content = self.pixels.texture.content;
        if (width as i32, height as i32) == (content.width, content.height) {
            return;
        }
        self.pixels.texture = canvas_texture(&self.pixels.context.device, (width, height));
        self.fresh = true;
    }

    /// 画布的纹理（交给合成器时从这里读）。
    pub(crate) fn texture(&self) -> &CanvasTexture {
        &self.pixels.texture
    }

    /// 画布的像素读回来：预乘的，一行接一行（和 [`tondo::Canvas::pixels`] 一样排）。要等显卡画完，
    /// 只给测试、截图用。
    pub fn read_pixels(&self) -> Vec<u8> {
        read_texture(&self.pixels.context, &self.pixels.texture.texture)
    }
}

/// 把 `texture`（每个像素 4 字节）读回来，一行接一行。要等显卡画完。
pub(crate) fn read_texture(context: &GpuContext, texture: &wgpu::Texture) -> Vec<u8> {
    context.renderer.lock().expect("画的时候不会出错").flush();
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
        self.pixels.texture.content
    }

    fn fresh(&self) -> bool {
        self.fresh
    }

    fn missing(&self) -> &[Rect] {
        &[]
    }

    /// 不挪：挪要把每个像素读一遍、写一遍，显卡重画一遍更省（驱动把铺成一色的压着存，几乎不花时间）。
    fn shift_pixels(&mut self, area: Rect, _shift: Shift) -> Rect {
        area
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
        renderer.render(steps, &self.texture);
    }
}

fn canvas_texture(device: &wgpu::Device, (width, height): (u32, u32)) -> CanvasTexture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tondo canvas"),
        size: extent(width.max(1), height.max(1)),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    CanvasTexture {
        view: texture.create_view(&Default::default()),
        texture,
        content: Rect::new(0, 0, width as i32, height as i32),
        glass: Arc::default(),
    }
}

pub(crate) fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}
