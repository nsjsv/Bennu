//! 图片：预乘透明度，字节顺序和画布一样（见 [`crate::Canvas`]），画的时候整行拷、不用换算。应用解好码
//! 交进来，框架按显示尺寸缩、画，带不带圆角都行。SVG 解析一次留着，按显示尺寸画成图片。

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use fast_image_resize::images::{TypedImage, TypedImageRef};
use fast_image_resize::pixels::U8x4;
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

use crate::corner::{CornerMask, RoundedShape};
use crate::raster::Raster;
use crate::scene::{share_bands, Command};
use crate::{Painter, Rect};

/// 缩图时一条多少像素：太窄的话相邻两条在接缝上重算的占得多。
const BAND_PIXELS: usize = 256 * 1024;

/// 一张图片。克隆只多一个引用；两张图「一样」指的是同一份像素（换图时控件靠它认出来要重缩）。
/// 能交给别的线程：缩略图在后台解码、预乘好整张交回界面，界面线程不碰像素。
#[derive(Clone)]
pub struct Image {
    pixels: Arc<Pixels>,
}

struct Pixels {
    width: u32,
    height: u32,
    /// 预乘透明度，一行接一行，字节顺序和画布一样。
    data: Box<[u8]>,
    /// 每个像素都不透明（照片）：画的时候整行拷，不用逐个看要不要混色。
    opaque: bool,
}

/// [`Image::watch`] 给的：不留着像素，只认得出是不是还是那一份。
pub struct ImageWatch(Weak<Pixels>);

impl ImageWatch {
    /// `image` 还是盯着的那一份像素（盯着的没了的话不是）。
    pub fn sees(&self, image: &Image) -> bool {
        self.image()
            .is_some_and(|watched| Arc::ptr_eq(&watched.pixels, &image.pixels))
    }

    /// 盯着的那张，还有人拿着的话。
    pub fn image(&self) -> Option<Image> {
        self.0.upgrade().map(|pixels| Image { pixels })
    }

    /// 盯着的像素还在。
    pub fn is_alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

/// 交进来的像素和说的尺寸对不上。
#[derive(Debug, PartialEq, Eq)]
pub struct WrongPixelCount {
    pub expected: usize,
    pub got: usize,
}

impl fmt::Display for WrongPixelCount {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "图片要 {} 个字节，给了 {}",
            self.expected, self.got
        )
    }
}

impl std::error::Error for WrongPixelCount {}

impl Image {
    /// 解码器给的直通透明度 RGBA：预乘、换成画布的字节顺序一次存起来（同一遍里做），之后画、缩都不用
    /// 再换算。
    pub fn from_rgba(width: u32, height: u32, mut rgba: Vec<u8>) -> Result<Self, WrongPixelCount> {
        check_length(width, height, rgba.len())?;
        for pixel in rgba.as_chunks_mut::<4>().0 {
            let alpha = u32::from(pixel[3]);
            let premultiply = |channel: u8| ((u32::from(channel) * alpha + 127) / 255) as u8;
            let [r, g, b, _] = *pixel;
            *pixel = [premultiply(b), premultiply(g), premultiply(r), pixel[3]];
        }
        Ok(Self::premultiplied(width, height, rgba))
    }

    /// `data` 每个像素都不透明、是画布的字节顺序（视频的一帧）：不用再扫一遍看透不透。
    pub(crate) fn opaque(width: u32, height: u32, data: Box<[u8]>) -> Self {
        Self {
            pixels: Arc::new(Pixels {
                width,
                height,
                data,
                opaque: true,
            }),
        }
    }

    /// 没有别人还拿着就把像素交回来，好给下一张用。
    pub(crate) fn into_data(self) -> Option<Box<[u8]>> {
        Arc::into_inner(self.pixels).map(|pixels| pixels.data)
    }

    /// `data` 已经预乘、是画布的字节顺序。
    pub(crate) fn premultiplied(width: u32, height: u32, data: Vec<u8>) -> Self {
        let opaque = data.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255);
        Self {
            pixels: Arc::new(Pixels {
                width,
                height,
                data: data.into_boxed_slice(),
                opaque,
            }),
        }
    }

    pub fn width(&self) -> u32 {
        self.pixels.width
    }

    /// 每个像素都不透明：盖在上面时底下的看不见。
    pub fn is_opaque(&self) -> bool {
        self.pixels.opaque
    }

    /// 这份像素的身份（地址）：拿来当缓存的键。只在这张图还活着时有意义。
    pub fn identity(&self) -> usize {
        Arc::as_ptr(&self.pixels) as usize
    }

    pub fn height(&self) -> u32 {
        self.pixels.height
    }

    /// 预乘的像素，一行接一行，字节顺序和画布一样（别的画法上传成纹理用）。
    pub fn premultiplied_pixels(&self) -> &[u8] {
        &self.pixels.data
    }

    /// 盯着这份像素：按 [`Image::identity`] 缓存它的（显卡上的纹理）拿这个认出像素已经没了——地址会被
    /// 新的图重用，只看地址会拿旧纹理画新图。
    pub fn watch(&self) -> ImageWatch {
        ImageWatch(Arc::downgrade(&self.pixels))
    }

    /// 缩放到 `width × height`（物理像素）。缩小按面积卷积，不糊、不闪；空图、零尺寸返回空图。
    pub fn scaled(&self, width: u32, height: u32) -> Image {
        if (width, height) == (self.width(), self.height()) {
            return self.clone();
        }
        self.resampled(None, width, height, Resample::Smooth)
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
        self.resampled(
            Some([left, top, right - left, bottom - top]),
            width,
            height,
            resample,
        )
    }

    fn resampled(
        &self,
        crop: Option<[f64; 4]>,
        width: u32,
        height: u32,
        resample: Resample,
    ) -> Image {
        let empty =
            || Self::premultiplied(width, height, vec![0; width as usize * height as usize * 4]);
        if width == 0 || height == 0 || self.width() == 0 || self.height() == 0 {
            return empty();
        }
        if crop
            .is_some_and(|[_, _, crop_width, crop_height]| crop_width <= 0.0 || crop_height <= 0.0)
        {
            return empty();
        }
        let source =
            TypedImageRef::<U8x4>::from_buffer(self.width(), self.height(), &self.pixels.data)
                .expect("建图时核对过像素数");
        let [left, top, crop_width, crop_height] =
            crop.unwrap_or([0.0, 0.0, f64::from(self.width()), f64::from(self.height())]);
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
        let options = ResizeOptions::new().resize_alg(algorithm).use_alpha(false);
        // 切成横条几个线程一起缩：每一条按自己在整块里的位置取原图，接起来和一次缩完的一样。
        let row = width as usize * 4;
        let band = (BAND_PIXELS / width as usize).max(1);
        let per_row = crop_height / f64::from(height);
        let mut pixels = vec![0; row * height as usize];
        let opaque = AtomicBool::new(true);
        share_bands(&mut pixels, row * band, |index, rows| {
            let first = index * band;
            let count = rows.len() / row;
            let mut target = TypedImage::<U8x4>::from_buffer(width, count as u32, rows)
                .expect("这一条正好这么多行");
            // 乘出来的可能比原图的底边多一丁点，夹回去。
            let edge = |row: usize| (top + per_row * row as f64).min(f64::from(self.height()));
            let from = edge(first);
            let options = options.crop(left, from, crop_width, edge(first + count) - from);
            Resizer::new()
                .resize_typed(&source, &mut target, &options)
                .expect("取的那一块在原图里面");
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
        Self {
            pixels: Arc::new(Pixels {
                width,
                height,
                data: pixels.into_boxed_slice(),
                opaque: opaque.into_inner(),
            }),
        }
    }
}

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

impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.pixels, &other.pixels)
    }
}

impl Eq for Image {}

impl fmt::Debug for Image {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Image({}×{})", self.width(), self.height())
    }
}

fn check_length(width: u32, height: u32, got: usize) -> Result<(), WrongPixelCount> {
    let expected = width as usize * height as usize * 4;
    if got == expected {
        Ok(())
    } else {
        Err(WrongPixelCount { expected, got })
    }
}

/// 解析好的 SVG（图标）。克隆只多一个引用；和 [`Image`] 一样能在后台解析好交回来。
#[derive(Clone)]
pub struct Svg {
    tree: Arc<usvg::Tree>,
}

impl Svg {
    /// 解析程序自带的 SVG（图标、自己生成的图）。不可信的文件（用户的、网上来的）不要交给它：
    /// 由应用在受限的解码进程里画成像素，用 [`Image`] 交进来。
    #[allow(
        clippy::disallowed_methods,
        reason = "只收程序自带的 SVG，见上面的说明；调用处各自写明来源"
    )]
    pub fn parse(data: &[u8]) -> Result<Self, usvg::Error> {
        let tree = usvg::Tree::from_data(data, &usvg::Options::default())?;
        Ok(Self {
            tree: Arc::new(tree),
        })
    }

    /// 这棵 SVG 的身份（地址），同 [`Image::identity`]。
    pub fn identity(&self) -> usize {
        Arc::as_ptr(&self.tree) as usize
    }

    /// 自己说的大小（宽、高）。
    pub fn size(&self) -> (f32, f32) {
        let size = self.tree.size();
        (size.width(), size.height())
    }

    /// 等比缩放画进 `width × height` 的图片里，居中，留出的地方透明。
    pub fn render(&self, width: u32, height: u32) -> Image {
        let Some(mut pixmap) = Pixmap::new(width.max(1), height.max(1)) else {
            return Image::premultiplied(0, 0, Vec::new());
        };
        let (own_width, own_height) = self.size();
        let scale = (width as f32 / own_width).min(height as f32 / own_height);
        let offset = (
            (width as f32 - own_width * scale) / 2.0,
            (height as f32 - own_height * scale) / 2.0,
        );
        let transform = Transform::from_scale(scale, scale).post_translate(offset.0, offset.1);
        resvg::render(&self.tree, transform, &mut pixmap.as_mut());
        // 画出来是预乘的 RGBA，换成画布的顺序。
        let (width, height) = (pixmap.width(), pixmap.height());
        let mut pixels = pixmap.take();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Image::premultiplied(width, height, pixels)
    }
}

impl PartialEq for Svg {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.tree, &other.tree)
    }
}

impl Eq for Svg {}

impl fmt::Debug for Svg {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (width, height) = self.size();
        write!(formatter, "Svg({width}×{height})")
    }
}

impl Painter<'_> {
    /// 把 `image` 的左上角放在 `origin`，只露出 `frame` 里的部分，`frame` 带 `radius` 的圆角
    /// （铺满裁掉两边的缩略图，圆角跟着露出来的那块走）。不透明的像素直接拷，半透明的混色。
    pub fn draw_image(&mut self, image: &Image, origin: (i32, i32), frame: Rect, radius: f32) {
        let placed = Rect::new(
            origin.0,
            origin.1,
            image.width() as i32,
            image.height() as i32,
        );
        let shown = placed.intersect(frame);
        if !shown.intersects(self.clip()) {
            return;
        }
        let rounded = (radius > 0.0).then(|| {
            let shape = RoundedShape::new(frame, radius, 0.0);
            (shape, self.caches.corners.mask_for(&shape))
        });
        self.record(
            shown,
            Command::Image {
                image: image.clone(),
                origin,
                frame,
                rounded,
            },
        );
    }
}

impl Painter<'_> {
    /// 一帧视频等比放进 `area`（物理像素）正中，不放大到超过 `area`；外面露出来的不画（底色是调用的人的事）。
    pub fn draw_video(&mut self, video: &crate::video::VideoFrame, area: Rect) {
        let scale = (area.width as f32 / video.width() as f32)
            .min(area.height as f32 / video.height() as f32);
        let (width, height) = (
            (video.width() as f32 * scale).round() as i32,
            (video.height() as f32 * scale).round() as i32,
        );
        if width <= 0 || height <= 0 {
            return;
        }
        let rect = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        if !rect.intersects(self.clip()) {
            return;
        }
        self.record(
            rect,
            Command::Video {
                video: video.clone(),
                rect,
                picture: std::sync::OnceLock::new(),
            },
        );
    }
}

impl Raster<'_> {
    /// 见 [`Painter::draw_image`]；`corners` 是 `frame` 的圆角的覆盖率表，没有圆角时没有。
    pub(crate) fn draw_image(
        &mut self,
        image: &Image,
        origin: (i32, i32),
        frame: Rect,
        corners: Option<&CornerMask>,
    ) {
        let placed = Rect::new(
            origin.0,
            origin.1,
            image.width() as i32,
            image.height() as i32,
        );
        let area = placed.intersect(frame).intersect(self.clip);
        if area.is_empty() {
            return;
        }
        let size = corners.map_or(0, |mask| mask.size);
        let rows =
            (frame.y + size).min(frame.bottom())..(frame.bottom() - size).max(frame.y + size);
        let source = &image.pixels.data;
        let stride = image.width() as usize * 4;
        for y in area.y..area.bottom() {
            // 角那几行：角上的像素按覆盖率淡掉，其余照常。
            let corner_row = corners.filter(|_| !rows.contains(&y)).map(|mask| {
                let row = if y < rows.start {
                    y - frame.y
                } else {
                    frame.bottom() - 1 - y
                };
                (
                    &mask.coverage[(row * size) as usize..((row + 1) * size) as usize],
                    mask.solid_from[row as usize],
                )
            });
            let line = &source[(y - origin.1) as usize * stride..][..stride];
            // 角上没盖满的那几列逐个按覆盖率淡掉；中间那段（含角里已经盖满的列）不透明的图整段拷，
            // 半透明的逐个混色。
            let (middle_from, middle_to) = match corner_row {
                Some((_, solid_from)) => (
                    (frame.x + solid_from).clamp(area.x, area.right()),
                    (frame.right() - solid_from).clamp(area.x, area.right()),
                ),
                None => (area.x, area.right()),
            };
            let middle_to = middle_to.max(middle_from);
            let copy = image.pixels.opaque && self.copies_opaque();
            if copy {
                let from = (middle_from - origin.0) as usize * 4;
                let length = (middle_to - middle_from) as usize * 4;
                self.span_mut(y, middle_from, middle_to)
                    .copy_from_slice(&line[from..from + length]);
            }
            let per_pixel = if copy { 0..0 } else { middle_from..middle_to };
            for x in (area.x..middle_from)
                .chain(per_pixel)
                .chain(middle_to..area.right())
            {
                let at = (x - origin.0) as usize * 4;
                let mut pixel: [u8; 4] = line[at..at + 4].try_into().expect("一个像素四个字节");
                if let Some((corner, _)) = corner_row {
                    let column = if x < frame.x + size {
                        Some(x - frame.x)
                    } else if x >= frame.right() - size {
                        Some(frame.right() - 1 - x)
                    } else {
                        None
                    };
                    if let Some(column) = column {
                        let cover = u32::from(corner[column as usize]);
                        pixel =
                            pixel.map(|channel| ((u32::from(channel) * cover + 127) / 255) as u8);
                    }
                }
                match pixel[3] {
                    0 => {}
                    255 if self.copies_opaque() => {
                        self.span_mut(y, x, x + 1).copy_from_slice(&pixel)
                    }
                    _ => self.blend_pixel(x, y, pixel),
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;
