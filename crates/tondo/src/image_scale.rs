//! 缩放图片。缩好的图（[`Image::scaled`]、[`Image::region_scaled`]）先只记着怎么缩，第一次用到像素才缩：画之前一帧里
//! 要用的分给画画的几个线程一起缩（[`crate::ready_pixels`]），排了版又没露出来的不缩。每一帧都换大小的
//! （[`crate::Painter::draw_image_region`]）不缩成一张图，画到哪几行缩哪几行。

use std::sync::atomic::{AtomicBool, Ordering};

use fast_image_resize::images::{TypedImage, TypedImageRef};
use fast_image_resize::pixels::U8x4;
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};

use crate::image::{Bitmap, Image};
use crate::scene::share_bands;

/// 缩图时一条多少像素：太窄的话相邻两条在接缝上重算的占得多。
pub(crate) const BAND_PIXELS: usize = 256 * 1024;

/// 缩放时怎么取像素。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Resample {
    /// 最清楚：缩小取面积平均，放大用三次插值。停下来以后用这个。
    #[default]
    Smooth,
    /// 双线性，快几倍：缩放、拖动动画的每一帧用这个，停下来再换成清楚的。
    Quick,
    /// 按像素块放大，不插值（看清一个个像素，放大到超过原图以后）。
    Pixels,
}

/// 一次缩放：取 `source` 的 `crop`（按它的像素算的 x、y、宽、高，在它里面），怎么取。
pub(crate) struct Scaling {
    pub(crate) source: Image,
    pub(crate) crop: [f64; 4],
    pub(crate) resample: Resample,
}

impl Image {
    /// 缩放到 `width × height`（物理像素）。缩小按面积卷积，不糊、不闪；空图、零尺寸返回空图。
    pub fn scaled(&self, width: u32, height: u32) -> Image {
        if (width, height) == (self.width(), self.height()) {
            return self.clone();
        }
        self.region_scaled(self.whole(), width, height, Resample::Smooth)
    }

    /// 只取 `region`（按原图像素算的 x、y、宽、高，可以带小数），缩放到 `width × height`：放大看图时
    /// 只缩看得见的那块，放到几十倍也只算一屏的像素。`region` 超出原图的部分不算。
    pub fn region_scaled(
        &self,
        region: [f64; 4],
        width: u32,
        height: u32,
        resample: Resample,
    ) -> Image {
        let [x, y, region_width, region_height] = region;
        let left = x.clamp(0.0, f64::from(self.width()));
        let top = y.clamp(0.0, f64::from(self.height()));
        let right = (x + region_width).clamp(left, f64::from(self.width()));
        let bottom = (y + region_height).clamp(top, f64::from(self.height()));
        let crop = [left, top, right - left, bottom - top];
        if width == 0 || height == 0 || crop[2] <= 0.0 || crop[3] <= 0.0 {
            let blank = vec![0; width as usize * height as usize * 4];
            return Self::premultiplied(width, height, blank);
        }
        let scaling = Scaling {
            source: self.clone(),
            crop,
            resample,
        };
        Self::to_scale(width, height, scaling)
    }

    /// 整张（[`Image::region_scaled`] 的 `region`）。
    pub fn whole(&self) -> [f64; 4] {
        [0.0, 0.0, f64::from(self.width()), f64::from(self.height())]
    }
}

impl Scaling {
    /// 缩到 `width × height`（都不是 0）。
    pub(crate) fn carry_out(&self, width: u32, height: u32) -> Bitmap {
        let [left, top, crop_width, crop_height] = self.crop;
        // 切成横条几个线程一起缩：每一条按自己在整块里的位置取原图，接起来和一次缩完的一样。
        let row = width as usize * 4;
        let band = (BAND_PIXELS / width as usize).max(1);
        let per_row = crop_height / f64::from(height);
        let mut pixels = vec![0; row * height as usize];
        let opaque = AtomicBool::new(true);
        share_bands(&mut pixels, row * band, |index, rows| {
            let first = index * band;
            let count = rows.len() / row;
            // 乘出来的可能比原图的底边多一丁点，夹回去。
            let edge =
                |row: usize| (top + per_row * row as f64).min(f64::from(self.source.height()));
            let from = edge(first);
            let crop = [left, from, crop_width, edge(first + count) - from];
            resize(&self.source, crop, self.resample, width, rows);
            for pixel in rows.as_chunks_mut::<4>().0 {
                let alpha = pixel[3];
                if alpha == 255 {
                    continue;
                }
                opaque.store(false, Ordering::Relaxed);
                // Lanczos 和 Catmull-Rom 有负的瓣：透明边上颜色会冲过透明度（预乘的颜色不能比透明度大），
                // 混色时一个通道就溢到下一个里去了。压回透明度以内。
                for channel in &mut pixel[..3] {
                    *channel = (*channel).min(alpha);
                }
            }
        });
        Bitmap {
            data: pixels.into_boxed_slice(),
            opaque: opaque.into_inner(),
        }
    }
}

/// 把 `source` 的 `crop` 缩进 `rows`（每行 `width` 个像素，预乘的，和画布一样的字节顺序）。
fn resize(source: &Image, crop: [f64; 4], resample: Resample, width: u32, rows: &mut [u8]) {
    let [left, top, crop_width, crop_height] = crop;
    let algorithm = match resample {
        // 缩小按 Lanczos 取面积平均（不糊、不闪）；放大用 Catmull-Rom，一样清楚、滤波窗口小一半。
        Resample::Smooth if f64::from(width) < crop_width => {
            ResizeAlg::Convolution(FilterType::Lanczos3)
        }
        Resample::Smooth => ResizeAlg::Convolution(FilterType::CatmullRom),
        Resample::Quick => ResizeAlg::Convolution(FilterType::Bilinear),
        Resample::Pixels => ResizeAlg::Nearest,
    };
    // 像素已经预乘过：不让它再乘、除一次透明度。
    let options = ResizeOptions::new()
        .resize_alg(algorithm)
        .use_alpha(false)
        .crop(left, top, crop_width, crop_height);
    let pixels = source.premultiplied_pixels();
    let source = TypedImageRef::<U8x4>::from_buffer(source.width(), source.height(), pixels)
        .expect("建图时核对过像素数");
    let height = (rows.len() / (width as usize * 4)) as u32;
    let mut target =
        TypedImage::<U8x4>::from_buffer(width, height, rows).expect("切的时候按整行切的");
    Resizer::new()
        .resize_typed(&source, &mut target, &options)
        .expect("取的那一块在原图里面");
}
