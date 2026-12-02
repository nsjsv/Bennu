//! 格式转换要的原图和照片信息：交给 worker 解，主程序拿回像素（保留色深）和改写好的 EXIF、ICC 字节。

use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;

use image::{DynamicImage, ImageBuffer, Pixel};

use crate::decode::{ffmpeg_failure, no_fds, open, unexpected};

use crate::memfd::map_sealed;
use crate::pool::DecoderPool;
use crate::protocol::{
    ConversionInfo, DecodeBound, ExifWithoutLocation, PhotoMetadataBytes, PixelLayout, Reply,
    Request,
};
use crate::{ffmpeg_still, DecodeError, SourceFile};

impl DecoderPool {
    /// 整张原图，保留色深、已按 EXIF 方向转正。内置解码器不认的用 ffmpeg 解成 8 位 RGBA。
    pub async fn conversion_picture(&self, path: &Path) -> Result<DynamicImage, DecodeError> {
        let source = open(path)?;
        let received = self
            .request(Request::ConversionSource, &[source.as_fd()])
            .await?;
        match received.message {
            Reply::ConversionSource(info) => picture(info, received.fds),
            Reply::NotBuiltin { unsupported } if received.fds.is_empty() => {
                let budget = self.memory_budget();
                let decoded = async {
                    let plan = ffmpeg_still::probe(path, budget).await?;
                    ffmpeg_still::decode(path, &plan, DecodeBound::FULL, budget).await
                };
                let pixels = decoded
                    .await
                    .map_err(|error| ffmpeg_failure(error, unsupported))?;
                image::RgbaImage::from_raw(
                    pixels.width(),
                    pixels.height(),
                    pixels.as_bytes().to_vec(),
                )
                .map(DynamicImage::ImageRgba8)
                .ok_or_else(|| DecodeError::Failed("ffmpeg returned too few pixels".to_owned()))
            }
            other => Err(unexpected(other)),
        }
    }

    /// 要带进转换输出的 EXIF、ICC（已经改写好，原样嵌进去）。
    pub async fn photo_metadata(
        &self,
        source: &SourceFile,
    ) -> Result<PhotoMetadataBytes, DecodeError> {
        match no_fds(
            self.request(Request::PhotoMetadata, &[source.as_fd()])
                .await?,
        )? {
            Reply::PhotoMetadata(metadata) => Ok(metadata),
            other => Err(unexpected(other)),
        }
    }

    /// 这张照片的 EXIF 去掉拍摄地点以后的样子（本来就没有时说没有）。
    pub async fn exif_without_location(
        &self,
        source: &SourceFile,
    ) -> Result<ExifWithoutLocation, DecodeError> {
        match no_fds(
            self.request(Request::ExifWithoutLocation, &[source.as_fd()])
                .await?,
        )? {
            Reply::ExifWithoutLocation(exif) => Ok(exif),
            other => Err(unexpected(other)),
        }
    }
}

fn picture(info: ConversionInfo, fds: Vec<OwnedFd>) -> Result<DynamicImage, DecodeError> {
    let protocol = |message: &str| DecodeError::Protocol(message.to_owned());
    let [fd]: [OwnedFd; 1] = fds
        .try_into()
        .map_err(|_| protocol("expected exactly one pixel memfd"))?;
    let len = info
        .pixel_bytes()
        .ok_or_else(|| protocol("invalid pixel size"))?;
    let bytes = map_sealed(fd, len).map_err(|error| DecodeError::Protocol(error.to_string()))?;
    let (width, height) = (info.pixels.width, info.pixels.height);
    let picture = match info.layout {
        PixelLayout::L8 => buffer(width, height, bytes.to_vec()).map(DynamicImage::ImageLuma8),
        PixelLayout::La8 => buffer(width, height, bytes.to_vec()).map(DynamicImage::ImageLumaA8),
        PixelLayout::Rgb8 => buffer(width, height, bytes.to_vec()).map(DynamicImage::ImageRgb8),
        PixelLayout::Rgba8 => buffer(width, height, bytes.to_vec()).map(DynamicImage::ImageRgba8),
        PixelLayout::L16 => buffer(width, height, words(&bytes)).map(DynamicImage::ImageLuma16),
        PixelLayout::La16 => buffer(width, height, words(&bytes)).map(DynamicImage::ImageLumaA16),
        PixelLayout::Rgb16 => buffer(width, height, words(&bytes)).map(DynamicImage::ImageRgb16),
        PixelLayout::Rgba16 => buffer(width, height, words(&bytes)).map(DynamicImage::ImageRgba16),
        PixelLayout::Rgb32F => buffer(width, height, floats(&bytes)).map(DynamicImage::ImageRgb32F),
        PixelLayout::Rgba32F => {
            buffer(width, height, floats(&bytes)).map(DynamicImage::ImageRgba32F)
        }
    };
    picture.ok_or_else(|| protocol("pixel memfd does not match the picture size"))
}

fn buffer<P: Pixel>(
    width: u32,
    height: u32,
    samples: Vec<P::Subpixel>,
) -> Option<ImageBuffer<P, Vec<P::Subpixel>>> {
    ImageBuffer::from_raw(width, height, samples)
}

/// worker 交的是它内存里的原样字节（同一台机器，本机字节序）。
fn words(bytes: &[u8]) -> Vec<u16> {
    bytes
        .as_chunks()
        .0
        .iter()
        .copied()
        .map(u16::from_ne_bytes)
        .collect()
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks()
        .0
        .iter()
        .copied()
        .map(f32::from_ne_bytes)
        .collect()
}
