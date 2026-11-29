//! 格式转换要的东西：整张原图（保留色深、已转正）和要带进输出的 EXIF、ICC。读照片信息也是解析不可信
//! 的文件，一样在这里做；主程序只拿回改写好的字节，原样嵌进输出。

use std::io::Cursor;

use exif::experimental::Writer;
use exif::{Field, In, Tag, Value};
use image::{DynamicImage, ImageDecoder, ImageReader};
use sandboxed_decoding::protocol::{ConversionInfo, PhotoMetadataBytes, PixelLayout, PixelSize};

use crate::image_decode::{self, Builtin, ImageDecodeError};
use crate::source::Source;

/// 转换后会错的字段：方向另写成“正常”（像素已摆正）；尺寸变了；厂商私有数据里
/// 存的是相对原文件的偏移，重写后会坏，还常占几十 KB。内嵌缩略图在第二个 IFD，整个不带。
const DROPPED_TAGS: [Tag; 6] = [
    Tag::Orientation,
    Tag::PixelXDimension,
    Tag::PixelYDimension,
    Tag::ImageWidth,
    Tag::ImageLength,
    Tag::MakerNote,
];
const UPRIGHT: u16 = 1;
/// ICC 头里色彩空间签名的位置；只带 RGB 的：CMYK/灰度源解出来已经是 RGB 像素。
const ICC_COLOR_SPACE: std::ops::Range<usize> = 16..20;
/// 回复走 JSON（一个字节最多占四个字符），两样加起来不超过一条消息的上限（16 MB）。正常照片的 EXIF
/// 几 KB 到几十 KB、ICC 几 KB 到几百 KB；更大的不带。
const MAX_EXIF_BYTES: usize = 1 << 20;
const MAX_ICC_BYTES: usize = 2 << 20;

/// 整张原图和它的像素布局；内置解码器不认的交给主程序用 ffmpeg 解。
pub(crate) fn picture(
    source: &Source,
) -> Result<Builtin<(ConversionInfo, DynamicImage)>, ImageDecodeError> {
    Ok(match image_decode::open_picture(source)? {
        Builtin::Done(picture) => {
            let picture = with_known_layout(picture);
            let info = ConversionInfo {
                layout: layout(&picture),
                pixels: PixelSize {
                    width: picture.width(),
                    height: picture.height(),
                },
            };
            Builtin::Done((info, picture))
        }
        Builtin::NeedsFfmpeg { unsupported } => Builtin::NeedsFfmpeg { unsupported },
    })
}

/// 以后的 image 版本加了新的像素类型时，按最宽的那种交（不丢精度）。
fn with_known_layout(picture: DynamicImage) -> DynamicImage {
    match picture {
        DynamicImage::ImageLuma8(_)
        | DynamicImage::ImageLumaA8(_)
        | DynamicImage::ImageRgb8(_)
        | DynamicImage::ImageRgba8(_)
        | DynamicImage::ImageLuma16(_)
        | DynamicImage::ImageLumaA16(_)
        | DynamicImage::ImageRgb16(_)
        | DynamicImage::ImageRgba16(_)
        | DynamicImage::ImageRgb32F(_)
        | DynamicImage::ImageRgba32F(_) => picture,
        other => DynamicImage::ImageRgba32F(other.to_rgba32f()),
    }
}

fn layout(picture: &DynamicImage) -> PixelLayout {
    match picture {
        DynamicImage::ImageLuma8(_) => PixelLayout::L8,
        DynamicImage::ImageLumaA8(_) => PixelLayout::La8,
        DynamicImage::ImageRgb8(_) => PixelLayout::Rgb8,
        DynamicImage::ImageLuma16(_) => PixelLayout::L16,
        DynamicImage::ImageLumaA16(_) => PixelLayout::La16,
        DynamicImage::ImageRgb16(_) => PixelLayout::Rgb16,
        DynamicImage::ImageRgba16(_) => PixelLayout::Rgba16,
        DynamicImage::ImageRgb32F(_) => PixelLayout::Rgb32F,
        DynamicImage::ImageRgba32F(_) => PixelLayout::Rgba32F,
        _ => PixelLayout::Rgba8,
    }
}

/// 只读文件头。读不出来就不带（转换本身照常）。
pub(crate) fn photo_metadata(source: &Source) -> PhotoMetadataBytes {
    PhotoMetadataBytes {
        exif: upright_exif(source).filter(|exif| exif.len() <= MAX_EXIF_BYTES),
        icc: rgb_icc(source).filter(|icc| icc.len() <= MAX_ICC_BYTES),
    }
}

fn upright_exif(source: &Source) -> Option<Vec<u8>> {
    let read = exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut source.buffered())
        .or_else(|error| {
            error.distill_partial_result(|errors| {
                eprintln!(
                    "bennu-decoder: {} exif fields could not be read; carrying the rest",
                    errors.len()
                );
            })
        });
    match read {
        Ok(exif) => rewritten_upright(&exif),
        // 信息坏了不该让整张图转换失败：像素没问题，只是没信息可带。
        Err(_) => None,
    }
}

fn rewritten_upright(exif: &exif::Exif) -> Option<Vec<u8>> {
    let upright = Field {
        tag: Tag::Orientation,
        ifd_num: In::PRIMARY,
        value: Value::Short(vec![UPRIGHT]),
    };
    let mut writer = Writer::new();
    for field in exif
        .fields()
        .filter(|field| field.ifd_num == In::PRIMARY && !DROPPED_TAGS.contains(&field.tag))
    {
        writer.push_field(field);
    }
    writer.push_field(&upright);
    let mut bytes = Cursor::new(Vec::new());
    writer.write(&mut bytes, exif.little_endian()).ok()?;
    Some(bytes.into_inner())
}

fn rgb_icc(source: &Source) -> Option<Vec<u8>> {
    let mut decoder = ImageReader::new(source.buffered())
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    decoder
        .icc_profile()
        .ok()
        .flatten()
        .filter(|icc| icc.get(ICC_COLOR_SPACE) == Some(b"RGB ".as_slice()))
}
