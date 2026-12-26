//! 图片：预乘透明度，字节顺序和画布一样（见 [`crate::Canvas`]），画的时候整行拷、不用换算。应用解好码
//! 交进来，框架按显示尺寸缩、画，带不带圆角都行。SVG 解析一次留着，按显示尺寸画成图片。

use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

use crate::corner::{CornerMask, RoundedShape};
use crate::image_region::ImageRegion;
use crate::image_scale::Scaling;
use crate::raster::Raster;
use crate::scene::Command;
use crate::{Painter, Rect};

/// 一张图片。克隆只多一个引用；两张图「一样」指的是同一份像素（换图时控件靠它认出来要重缩）。
/// 能交给别的线程：缩略图在后台解码、预乘好整张交回界面，界面线程不碰像素。
#[derive(Clone)]
pub struct Image {
    pixels: Arc<Pixels>,
}

struct Pixels {
    width: u32,
    height: u32,
    /// 还没缩的（[`crate::image_scale`]）没有，第一次用到时按 `scaling` 缩好。
    bitmap: OnceLock<Bitmap>,
    /// 缩好了就放掉原图。
    scaling: Mutex<Option<Scaling>>,
}

pub(crate) struct Bitmap {
    /// 预乘透明度，一行接一行，字节顺序和画布一样。
    pub(crate) data: Box<[u8]>,
    /// 每个像素都不透明（照片）：画的时候整行拷，不用逐个看要不要混色。
    pub(crate) opaque: bool,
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
        let bitmap = Bitmap { data, opaque: true };
        Self::new(width, height, OnceLock::from(bitmap), None)
    }

    /// 没有别人还拿着就把像素交回来，好给下一张用。
    pub(crate) fn into_data(self) -> Option<Box<[u8]>> {
        let pixels = Arc::into_inner(self.pixels)?;
        pixels.bitmap.into_inner().map(|bitmap| bitmap.data)
    }

    /// `data` 已经预乘、是画布的字节顺序。
    pub(crate) fn premultiplied(width: u32, height: u32, data: Vec<u8>) -> Self {
        let opaque = data.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255);
        let bitmap = Bitmap {
            data: data.into_boxed_slice(),
            opaque,
        };
        Self::new(width, height, OnceLock::from(bitmap), None)
    }

    /// 用到像素时才按 `scaling` 缩到 `width × height`。
    pub(crate) fn to_scale(width: u32, height: u32, scaling: Scaling) -> Self {
        Self::new(width, height, OnceLock::new(), Some(scaling))
    }

    fn new(width: u32, height: u32, bitmap: OnceLock<Bitmap>, scaling: Option<Scaling>) -> Self {
        Self {
            pixels: Arc::new(Pixels {
                width,
                height,
                bitmap,
                scaling: Mutex::new(scaling),
            }),
        }
    }

    fn bitmap(&self) -> &Bitmap {
        self.pixels.bitmap.get_or_init(|| {
            let mut scaling = self.pixels.scaling.lock().expect("取出来时不会出错");
            let scaling = scaling.take().expect("还没缩的记着怎么缩");
            scaling.carry_out(self.width(), self.height())
        })
    }

    /// 还没缩的话，缩它一共要碰多少个像素。
    pub(crate) fn yet_to_scale(&self) -> Option<u64> {
        if self.pixels.bitmap.get().is_some() {
            return None;
        }
        let scaling = self.pixels.scaling.lock().expect("取出来时不会出错");
        let [_, _, width, height] = scaling.as_ref()?.crop;
        let drawn = u64::from(self.width()) * u64::from(self.height());
        Some((width * height) as u64 + drawn)
    }

    pub fn width(&self) -> u32 {
        self.pixels.width
    }

    /// 左上角放在 `origin` 时占哪。
    fn placed_at(&self, origin: (i32, i32)) -> Rect {
        let size = (self.width() as i32, self.height() as i32);
        Rect::new(origin.0, origin.1, size.0, size.1)
    }

    /// 每个像素都不透明：盖在上面时底下的看不见。
    pub fn is_opaque(&self) -> bool {
        self.bitmap().opaque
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
        &self.bitmap().data
    }

    /// 盯着这份像素：按 [`Image::identity`] 缓存它的（显卡上的纹理）拿这个认出像素已经没了——地址会被
    /// 新的图重用，只看地址会拿旧纹理画新图。
    pub fn watch(&self) -> ImageWatch {
        ImageWatch(Arc::downgrade(&self.pixels))
    }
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
        let placed = image.placed_at(origin);
        self.place_image(placed, frame, radius, |rounded| Command::Image {
            image: image.clone(),
            origin,
            frame,
            rounded,
        });
    }

    /// `image` 的 `region`（按它的像素算的 x、y、宽、高，在它里面）画成 `rect` 那么大，画的时候才缩（[`Resample::Quick`]），
    /// 不另存一张：每一帧都换大小的（飞着、缩放着的图）用这个，停下来再画缩清楚的。整张原来大小的照拷。`frame`、
    /// `radius` 同 [`Self::draw_image`]。
    pub fn draw_image_region(
        &mut self,
        image: &Image,
        region: [f64; 4],
        rect: Rect,
        frame: Rect,
        radius: f32,
    ) {
        let origin = (rect.x, rect.y);
        if region == image.whole() && rect == image.placed_at(origin) {
            return self.draw_image(image, origin, frame, radius);
        }
        self.place_image(rect, frame, radius, |rounded| Command::ImageRegion {
            drawn: Box::new(ImageRegion::new(image.clone(), region, rect)),
            frame,
            rounded,
        });
    }

    fn place_image(
        &mut self,
        placed: Rect,
        frame: Rect,
        radius: f32,
        command: impl FnOnce(Option<(RoundedShape, Arc<CornerMask>)>) -> Command,
    ) {
        let shown = placed.intersect(frame);
        if !shown.intersects(self.clip()) {
            return;
        }
        let rounded = (radius > 0.0).then(|| {
            let shape = RoundedShape::new(frame, radius, 0.0);
            (shape, self.caches.corners.mask_for(&shape))
        });
        self.record(shown, command(rounded));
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

/// 摆好的一块像素：占 `placed`，一行接一行。
pub(crate) struct Laid<'a> {
    pub(crate) placed: Rect,
    pub(crate) data: &'a [u8],
    pub(crate) opaque: bool,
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
        let Bitmap { data, opaque } = image.bitmap();
        let laid = Laid {
            placed: image.placed_at(origin),
            data,
            opaque: *opaque,
        };
        self.lay(&laid, frame, corners);
    }

    pub(crate) fn lay(&mut self, laid: &Laid, frame: Rect, corners: Option<&CornerMask>) {
        let placed = laid.placed;
        let area = placed.intersect(frame).intersect(self.clip);
        if area.is_empty() {
            return;
        }
        let size = corners.map_or(0, |mask| mask.size);
        let rows =
            (frame.y + size).min(frame.bottom())..(frame.bottom() - size).max(frame.y + size);
        let stride = placed.width as usize * 4;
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
            let line = &laid.data[(y - placed.y) as usize * stride..][..stride];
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
            let copy = laid.opaque && self.copies_opaque();
            if copy {
                let from = (middle_from - placed.x) as usize * 4;
                let length = (middle_to - middle_from) as usize * 4;
                self.span_mut(y, middle_from, middle_to)
                    .copy_from_slice(&line[from..from + length]);
            }
            let per_pixel = if copy { 0..0 } else { middle_from..middle_to };
            for x in (area.x..middle_from)
                .chain(per_pixel)
                .chain(middle_to..area.right())
            {
                let at = (x - placed.x) as usize * 4;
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
