//! 预览、缩略图、格式转换共用的图片解码。像素图先给内置解码器；不认得的告诉主程序，由主程序交给
//! ffmpeg；相机 RAW 取里面自带的 JPEG 预览图。出来的都是按方向转正的 RGBA，可以要求不超过某个大小
//! （预览按屏幕大小、缩略图按档位），大图不用先解成原尺寸再缩：JPEG、PNG、TIFF 边读边缩，
//! 其余整图解码前向主程序要内存预算。

mod area_shrink;
mod camera_raw;
mod facts;
mod iso_media;
mod jpeg_rows;
mod png_rows;
mod row_reader;
mod tiff;
mod tiff_rows;
pub mod tiles;

pub use facts::image_facts;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use sandboxed_decoding::protocol::{DecodeBound, RasterSource};
use thiserror::Error;

use self::row_reader::RowReader;
use crate::memory_grant;
use crate::source::{Source, SourceReader};

#[derive(Debug, Error)]
pub enum ImageDecodeError {
    #[error("could not read image: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not decode image: {0}")]
    Image(#[from] image::ImageError),
    #[error("this camera raw file has no preview picture that can be shown")]
    NoEmbeddedPreview,
}

/// 内置解码器的结论：解出来了，或者要主程序改用 ffmpeg。
#[derive(Debug)]
pub enum Builtin<T> {
    Done(T),
    /// `unsupported`：认得格式但不支持这种写法时内置解码器的原话；ffmpeg 也不行就报它，
    /// 没装 ffmpeg 不该被说成「缺 ffmpeg」。
    NeedsFfmpeg {
        unsupported: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    /// 转正后的像素，不超过要求的大小。
    pub pixels: image::RgbaImage,
    /// 转正后的原图大小（1:1 显示、图片信息用）。
    pub width: u32,
    pub height: u32,
    /// 有没有透明（半透明）的像素：有才在底下垫棋盘格。
    pub has_alpha: bool,
}

/// 转正后的原图大小。只读文件头。
pub fn image_dimensions(
    source: &Source,
    kind: RasterSource,
) -> Result<Builtin<(u32, u32)>, ImageDecodeError> {
    match kind {
        RasterSource::Picture => builtin_or_ffmpeg(builtin_decoder(source).map(|decoder| {
            decoder.map(|mut decoder| {
                let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
                oriented_dimensions(decoder.dimensions(), orientation)
            })
        })),
        RasterSource::CameraRaw => {
            let preview = camera_raw::find_embedded_preview(source)?;
            let (decoder, orientation) = preview.decoder(source)?;
            Ok(Builtin::Done(oriented_dimensions(
                decoder.dimensions(),
                orientation,
            )))
        }
    }
}

pub fn decode_image(
    source: &Source,
    kind: RasterSource,
    bound: DecodeBound,
) -> Result<Builtin<DecodedImage>, ImageDecodeError> {
    match kind {
        RasterSource::Picture => builtin_or_ffmpeg(decode_builtin(source, bound)),
        RasterSource::CameraRaw => {
            let preview = camera_raw::find_embedded_preview(source)?;
            let shrunk = shrink_jpeg(source, preview.start, preview.raw_orientation, bound)?;
            if let Some(shrunk) = shrunk {
                return Ok(Builtin::Done(shrunk));
            }
            let (decoder, orientation) = preview.decoder(source)?;
            decode_whole(decoder, orientation, bound).map(Builtin::Done)
        }
    }
}

/// 内置解码器认得的格式。要缩小的，能逐行读就边读边缩，手里只有几行；不用缩的、只能整张读的写法（隔行 PNG、
/// CMYK JPEG、WebP……）整解，超出预算的占满整个预算独自解。都不交给 ffmpeg：它同样要解整图，还多一份
/// 格式转换（4000×3000 的 16 位 TIFF 在 ffmpeg 里要 148 MB）。
fn decode_builtin(
    source: &Source,
    bound: DecodeBound,
) -> Result<Option<DecodedImage>, ImageDecodeError> {
    let Some(reader) = guessed_reader(source)? else {
        return Ok(None);
    };
    let format = reader.format();
    // 先于通用解码器：image 的 JPEG 解码器一建就把整个文件读进内存。
    if format == Some(ImageFormat::Jpeg) {
        if let Some(shrunk) = shrink_jpeg(source, 0, None, bound)? {
            return Ok(Some(shrunk));
        }
    }
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let plan = ShrinkPlan::new(decoder.dimensions(), orientation, bound);
    let rows = match format {
        Some(format @ (ImageFormat::Png | ImageFormat::Tiff)) if plan.shrinks() => {
            row_reader::open(source, format)?
        }
        _ => None,
    };
    match rows {
        Some(mut rows) => plan.shrink_rows(rows.as_mut()).map(Some),
        None => decode_whole(decoder, orientation, bound).map(Some),
    }
}

/// 从文件的 `start` 处边解边缩一张 JPEG，方向照 `recorded_orientation`，没有就看它自己的 EXIF。不用缩的、
/// libjpeg 读不了的（CMYK、坏文件）返回 `None`，交给通用解码器，由它给出结果或错误。
fn shrink_jpeg(
    source: &Source,
    start: u64,
    recorded_orientation: Option<Orientation>,
    bound: DecodeBound,
) -> Result<Option<DecodedImage>, ImageDecodeError> {
    let Ok(Some(file)) = jpeg_rows::JpegFile::open(source, start) else {
        return Ok(None);
    };
    let orientation = recorded_orientation.unwrap_or(file.orientation());
    let plan = ShrinkPlan::new(file.dimensions(), orientation, bound);
    if !plan.shrinks() {
        return Ok(None);
    }
    let mut rows = file.rows_at_least(plan.stored_target)?;
    plan.shrink_rows(&mut rows).map(Some)
}

/// 格式转换用：内置格式原样解（保留 16 位等色深）并按 EXIF 方向摆正。输出不再带原来的方向标记，
/// 像素必须是正的。
pub fn open_picture(source: &Source) -> Result<Builtin<DynamicImage>, ImageDecodeError> {
    builtin_or_ffmpeg(
        builtin_decoder(source).and_then(|decoder| decoder.map(decode_upright).transpose()),
    )
}

/// 内置解码器认不得（`Ok(None)`）或认得格式但不支持这种写法（某些 AVIF 变体）时交给 ffmpeg。数据
/// 坏了不转交：ffmpeg 会把截断的图补成半张灰图显示出来。
fn builtin_or_ffmpeg<T>(
    builtin: Result<Option<T>, ImageDecodeError>,
) -> Result<Builtin<T>, ImageDecodeError> {
    match builtin {
        Ok(Some(value)) => Ok(Builtin::Done(value)),
        Ok(None) => Ok(Builtin::NeedsFfmpeg { unsupported: None }),
        Err(error @ ImageDecodeError::Image(image::ImageError::Unsupported(_))) => {
            Ok(Builtin::NeedsFfmpeg {
                unsupported: Some(error.to_string()),
            })
        }
        Err(error) => Err(error),
    }
}

/// 按内容猜格式；猜不出或这个格式没编进来时返回 None。
fn guessed_reader(
    source: &Source,
) -> Result<Option<ImageReader<std::io::BufReader<SourceReader>>>, ImageDecodeError> {
    let reader = ImageReader::new(source.buffered()).with_guessed_format()?;
    Ok(reader
        .format()
        .is_some_and(|format| format.reading_enabled())
        .then_some(reader))
}

fn decode_upright(mut decoder: impl ImageDecoder) -> Result<DynamicImage, ImageDecodeError> {
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn builtin_decoder(source: &Source) -> Result<Option<impl ImageDecoder>, ImageDecodeError> {
    guessed_reader(source)?
        .map(|reader| Ok(reader.into_decoder()?))
        .transpose()
}

/// 整图解出来再缩；解之前在共享的解码预算里占好位置。
fn decode_whole(
    mut decoder: impl ImageDecoder,
    orientation: Orientation,
    bound: DecodeBound,
) -> Result<DecodedImage, ImageDecodeError> {
    memory_grant::reserve(decoder.total_bytes());
    let mut limits = image::Limits::default();
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    let plan = ShrinkPlan::new(decoder.dimensions(), orientation, bound);
    Ok(plan.finish(DynamicImage::from_decoder(decoder)?))
}

/// 一张图要缩成多大。`width`×`height` 是转正后的原图大小；`stored_target` 是按文件里存的方向
/// 要缩到的大小（转正放在缩完以后，少转些像素）。
struct ShrinkPlan {
    orientation: Orientation,
    width: u32,
    height: u32,
    stored: (u32, u32),
    stored_target: (u32, u32),
}

impl ShrinkPlan {
    fn new(stored: (u32, u32), orientation: Orientation, bound: DecodeBound) -> Self {
        let (width, height) = oriented_dimensions(stored, orientation);
        let (fit_width, fit_height) = bound.fit(width, height);
        let stored_target = if swaps_axes(orientation) {
            (fit_height, fit_width)
        } else {
            (fit_width, fit_height)
        };
        Self {
            orientation,
            width,
            height,
            stored,
            stored_target,
        }
    }

    fn shrinks(&self) -> bool {
        self.stored_target != self.stored
    }

    fn shrink_rows(&self, rows: &mut dyn RowReader) -> Result<DecodedImage, ImageDecodeError> {
        let pixels = row_reader::shrink(rows, self.stored_target)?;
        Ok(self.finish(DynamicImage::ImageRgba8(pixels)))
    }

    /// 缩到目标大小、转正、换成 RGBA。`image` 不小于目标。
    fn finish(&self, image: DynamicImage) -> DecodedImage {
        let has_alpha_channel = image.color().has_alpha();
        let mut image = if (image.width(), image.height()) == self.stored_target {
            image
        } else {
            image.thumbnail(self.stored_target.0, self.stored_target.1)
        };
        image.apply_orientation(self.orientation);
        let pixels = image.into_rgba8();
        DecodedImage {
            // 没有透明通道的格式不用一个个像素看。
            has_alpha: has_alpha_channel && has_transparent_pixel(&pixels),
            pixels,
            width: self.width,
            height: self.height,
        }
    }
}

fn decoding_error(
    format: ImageFormat,
    error: impl Into<Box<dyn std::error::Error + Send + Sync>>,
) -> ImageDecodeError {
    ImageDecodeError::Image(image::ImageError::Decoding(
        image::error::DecodingError::new(image::error::ImageFormatHint::Exact(format), error),
    ))
}

fn has_transparent_pixel(pixels: &image::RgbaImage) -> bool {
    pixels.pixels().any(|pixel| pixel.0[3] < u8::MAX)
}

pub fn oriented_dimensions((width, height): (u32, u32), orientation: Orientation) -> (u32, u32) {
    if swaps_axes(orientation) {
        (height, width)
    } else {
        (width, height)
    }
}

fn swaps_axes(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

#[cfg(test)]
mod by_path;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod row_reader_tests;

#[cfg(test)]
mod shrink_tests;
