use bennu_localization::io_error_text;
use std::path::{Path, PathBuf};

use std::sync::Arc;

use crate::picture::Picture;
use crate::unreadable::MediaSort;
use file_core::{ImageKind, RasterSource};
use sandboxed_decoding::protocol::{DecodeBound, PixelSize, SvgInfo, SvgView};
use sandboxed_decoding::{
    DecodeError, DecodedImage, DecoderPool, RgbaPixels, SourceFile, SvgSession,
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

/// 解原图（整张或切块）一次只解一张：几张超大图同时解会叠出几倍的内存。
pub(crate) static ORIGINAL_IMAGE_DECODE_SEMAPHORE: Semaphore = Semaphore::const_new(1);
const ORIGINAL_IMAGE_PLACEHOLDER_MAX_EDGE: u32 = 512;
/// SVG 先渲染的整张最多这么大：更大的屏幕、放大后要的细节按看得见的部分另渲染（`svg_detail`）。
const SVG_BASE_MAX_EDGE: u32 = 4096;

/// 读图片尺寸失败：没装 ffmpeg 要显示安装命令，其余只显示原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageProbeError {
    FfmpegMissing,
    Failed(String),
}

/// 打开图片前先看的：转正后的尺寸（都不是 0）、是不是动图（GIF/WebP/APNG 有两帧以上，按动图播）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageProbe {
    pub width: u32,
    pub height: u32,
    pub animated: bool,
}

/// 尺寸和是不是动图在解码进程里一次看完。名字认不出类型、但用户在设置里加了后缀的，按普通像素图试。
pub(crate) async fn probe_image(path: PathBuf) -> Result<ImageProbe, ImageProbeError> {
    let pool = DecoderPool::shared();
    let probe = match file_core::media_by_name(&path).image_kind() {
        Some(ImageKind::Vector) => {
            let source = SourceFile::open(&path)
                .map_err(|error| ImageProbeError::Failed(io_error_text(&error)))?;
            pool.svg_info(&source).await.map(|info| {
                let size = info.rounded_size();
                sandboxed_decoding::protocol::ImageProbe {
                    width: size.width,
                    height: size.height,
                    animated: false,
                }
            })
        }
        Some(ImageKind::Raster(kind)) => pool.probe_picture(&path, kind).await,
        None => pool.probe_picture(&path, RasterSource::Picture).await,
    };
    match probe {
        Ok(probe) if probe.width == 0 || probe.height == 0 => Err(ImageProbeError::Failed(
            MediaSort::Image.broken(&path, "zero dimensions"),
        )),
        Ok(probe) => Ok(ImageProbe {
            width: probe.width,
            height: probe.height,
            animated: probe.animated,
        }),
        Err(DecodeError::FfmpegMissing) => Err(ImageProbeError::FfmpegMissing),
        Err(error) => Err(ImageProbeError::Failed(
            MediaSort::Image.not_decoded(&path, &error),
        )),
    }
}

#[derive(Debug, Clone)]
pub enum OriginalImagePreview {
    Raster {
        raster_handle: Picture,
        placeholder_handle: Picture,
        /// 转正后的原图大小；解出来的像素可能小一些（`pixel_width`）。
        width: u32,
        height: u32,
        pixel_width: u32,
        has_alpha: bool,
    },
    Svg {
        /// 整张按屏幕大小渲染的那张；放大到超过它时再按需渲染看得见的部分（`session`）。
        base_handle: Picture,
        base_pixel_width: u32,
        info: SvgInfo,
        session: SharedSvgSession,
    },
}

/// 开着的 SVG 会话（解码进程里留着解析好的树），预览内容的几份拷贝共用；最后一份放掉时那个进程
/// 跟着结束。
#[derive(Debug, Clone)]
pub struct SharedSvgSession(pub(crate) Arc<tokio::sync::Mutex<SvgSession>>);

/// 解原图时顺带存的那一档缩略图（见 `thumbnails::store_decoded_thumbnail`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewThumbnailStore {
    pub cache_dir: PathBuf,
    pub request: thumbnails::ThumbnailRequest,
}

/// `bound`：按屏幕大小解（放大到超过它时再用 `DecodeBound::FULL` 解一次原图）。解码在受限的解码
/// 进程里；取消时那个进程直接杀掉，不再把没人要的图解完。
pub(crate) async fn load_original_image_preview(
    path: PathBuf,
    bound: DecodeBound,
    cancellation: CancellationToken,
    placeholder_handle: Option<Picture>,
    thumbnail: Option<PreviewThumbnailStore>,
) -> Result<OriginalImagePreview, String> {
    // 三处都先看取消：取消和别的分支同时就绪时，取消了的加载不再往下解码、不报解码错误。
    let _permit = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(original_image_preview_cancelled(&path)),
        permit = ORIGINAL_IMAGE_DECODE_SEMAPHORE.acquire() => permit
            .map_err(|_| "original image decoder is unavailable".to_owned())?,
    };
    // 名字认不出类型、但用户在设置里加了后缀的，按普通像素图试。
    let kind = match file_core::media_by_name(&path).image_kind() {
        Some(ImageKind::Vector) => {
            return tokio::select! {
                biased;
                _ = cancellation.cancelled() => Err(original_image_preview_cancelled(&path)),
                preview = load_svg_preview(&path, bound) => preview,
            }
        }
        Some(ImageKind::Raster(kind)) => kind,
        None => RasterSource::Picture,
    };
    // 缩略图记的源文件版本在解码之前读：解码途中文件变了，存下的这份下次对不上、会重做。
    let thumbnail = match thumbnail {
        Some(target) => tokio::fs::metadata(&path).await.ok().map(|metadata| {
            let facts = thumbnails::ThumbnailSourceMetadata {
                len: metadata.len(),
                modified: metadata.modified().ok(),
            };
            (target, facts)
        }),
        None => None,
    };
    let decoded = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(original_image_preview_cancelled(&path)),
        decoded = DecoderPool::shared().decode_picture(&path, kind, bound) => decoded
            .map_err(|error| MediaSort::Image.not_decoded(&path, &error))?,
    };
    // 缩小、压缩 PNG 都要算一会儿，放到 blocking 线程池。
    tokio::task::spawn_blocking(move || {
        finish_original_preview(&path, decoded, placeholder_handle, thumbnail)
    })
    .await
    .map_err(|error| format!("could not finish the original image preview: {error}"))
}

/// 还没翻到的照片先解好：不动的像素图、文件不大过 `limit`（0 是不限）的才解。`thumbnail` 按原图多大说顺带存哪一档。
pub async fn read_ahead(
    path: PathBuf,
    limit: u64,
    bound: DecodeBound,
    placeholder_handle: Option<Picture>,
    cancellation: CancellationToken,
    thumbnail: impl FnOnce((u32, u32)) -> Option<PreviewThumbnailStore>,
) -> Result<OriginalImagePreview, String> {
    let looked_at = async {
        let metadata = tokio::fs::metadata(&path).await;
        let len = metadata.map_err(|error| io_error_text(&error))?.len();
        if limit != 0 && len > limit {
            return Err(format!("{len} bytes is over the limit"));
        }
        match probe_image(path.clone()).await {
            Ok(probe) if probe.animated => Err("animated".to_owned()),
            Ok(probe) => Ok((probe.width, probe.height)),
            Err(ImageProbeError::FfmpegMissing) => Err("ffmpeg is missing".to_owned()),
            Err(ImageProbeError::Failed(error)) => Err(error),
        }
    };
    let size = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(original_image_preview_cancelled(&path)),
        size = looked_at => size?,
    };
    let thumbnail = thumbnail(size);
    load_original_image_preview(path, bound, cancellation, placeholder_handle, thumbnail).await
}

/// 顺带存预览档位缩略图、做占位小图，交给界面的句柄直接引用解码进程交回的像素。
fn finish_original_preview(
    path: &Path,
    decoded: DecodedImage,
    placeholder_handle: Option<Picture>,
    thumbnail: Option<(PreviewThumbnailStore, thumbnails::ThumbnailSourceMetadata)>,
) -> OriginalImagePreview {
    let (width, height) = (decoded.width, decoded.height);
    let raster = decoded.pixels;
    if let Some((target, facts)) = thumbnail {
        // 存不下只是下次还得解原图，预览照常。
        if let Err(error) = thumbnails::store_decoded_thumbnail(
            &target.cache_dir,
            &target.request,
            facts,
            (width, height),
            &raster,
        ) {
            tracing::debug!(
                target: "bennu_preview::image",
                path = ?path,
                %error,
                "preview thumbnail was not stored"
            );
        }
    }
    let placeholder_handle = placeholder_handle.unwrap_or_else(|| placeholder(&raster));
    OriginalImagePreview::Raster {
        pixel_width: raster.width(),
        raster_handle: Picture::from_rgba(raster.width(), raster.height(), raster.into_bytes()),
        placeholder_handle,
        width,
        height,
        has_alpha: decoded.has_alpha,
    }
}

fn placeholder(raster: &RgbaPixels) -> Picture {
    let (width, height) = DecodeBound::within(
        ORIGINAL_IMAGE_PLACEHOLDER_MAX_EDGE,
        ORIGINAL_IMAGE_PLACEHOLDER_MAX_EDGE,
    )
    .fit(raster.width(), raster.height());
    let view = ::image::ImageBuffer::<::image::Rgba<u8>, &[u8]>::from_raw(
        raster.width(),
        raster.height(),
        raster.as_bytes(),
    )
    .expect("RgbaPixels always holds width × height × 4 bytes");
    let small = ::image::imageops::thumbnail(&view, width, height);
    Picture::from_rgba(small.width(), small.height(), small.into_raw())
}

/// SVG 在解码进程里解析一次、留着；先按屏幕大小（`bound`，小图也放大到它）渲染整张。
async fn load_svg_preview(path: &Path, bound: DecodeBound) -> Result<OriginalImagePreview, String> {
    let failed = |error: DecodeError| MediaSort::Image.not_decoded(path, &error);
    let source = SourceFile::open(path).map_err(|error| io_error_text(&error))?;
    let mut session = DecoderPool::shared()
        .open_svg(&source)
        .await
        .map_err(failed)?;
    let info = session.info();
    let (max_width, max_height) = (
        bound.max_width().min(SVG_BASE_MAX_EDGE),
        bound.max_height().min(SVG_BASE_MAX_EDGE),
    );
    let scale = (max_width as f32 / info.width).min(max_height as f32 / info.height);
    let pixels = PixelSize {
        width: (info.width * scale).round().max(1.0) as u32,
        height: (info.height * scale).round().max(1.0) as u32,
    };
    let whole = SvgView {
        x: 0.0,
        y: 0.0,
        width: info.width,
        height: info.height,
    };
    let base = session.render(whole, pixels).await.map_err(failed)?;
    Ok(OriginalImagePreview::Svg {
        base_pixel_width: base.width(),
        base_handle: Picture::from_rgba(base.width(), base.height(), base.into_bytes()),
        info,
        session: SharedSvgSession(Arc::new(tokio::sync::Mutex::new(session))),
    })
}

fn original_image_preview_cancelled(path: &Path) -> String {
    format!("original image preview cancelled for {path:?}")
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "测试只解自己造的、自己产出的文件"
)]
mod tests {
    use std::io::Cursor;

    use ::image::ImageDecoder;

    use super::*;
    use crate::picture::pixel_size;
    use ::image::ImageEncoder;
    use tempfile::tempdir;

    #[tokio::test]
    async fn loads_png_as_rgba_source_with_full_dimensions() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("photo.png");
        let source =
            ::image::RgbaImage::from_fn(3, 2, |x, y| ::image::Rgba([x as u8, y as u8, 7, 255]));
        source
            .save_with_format(&path, ::image::ImageFormat::Png)
            .unwrap();

        let preview = load_original_image_preview(
            path,
            DecodeBound::FULL,
            CancellationToken::new(),
            None,
            None,
        )
        .await
        .unwrap();
        let OriginalImagePreview::Raster {
            raster_handle,
            placeholder_handle,
            width,
            height,
            ..
        } = preview
        else {
            panic!("PNG must load as a raster preview");
        };
        assert_eq!((width, height), (3, 2));
        assert_eq!(pixel_size(&raster_handle), (3, 2));
        assert_eq!(pixel_size(&placeholder_handle), (3, 2));
    }

    /// 原图解出来时顺带存预览档位缩略图：之后只读缓存就能拿到，不用再解一遍。
    #[tokio::test]
    async fn the_decoded_original_stores_the_preview_thumbnail() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("photo.png");
        ::image::RgbaImage::from_pixel(1600, 1200, ::image::Rgba([1, 2, 3, 255]))
            .save_with_format(&path, ::image::ImageFormat::Png)
            .unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let request = thumbnails::ThumbnailRequest::new(
            &path,
            thumbnails::ThumbnailSourceMetadata {
                len: metadata.len(),
                modified: metadata.modified().ok(),
            },
            1024,
        );
        let cache_dir = directory.path().join("cache");

        load_original_image_preview(
            path,
            DecodeBound::within(1200, 1200),
            CancellationToken::new(),
            None,
            Some(PreviewThumbnailStore {
                cache_dir: cache_dir.clone(),
                request: request.clone(),
            }),
        )
        .await
        .unwrap();

        let stored = thumbnails::load_cached_thumbnail(&cache_dir, request)
            .await
            .unwrap()
            .expect("the preview size is cached");
        assert_eq!((stored.width, stored.height), (1024, 768));
    }

    /// 没翻到的不去解太大的、会动的：前一种用户说了不自动读，后一种翻到时按动图播。
    #[tokio::test]
    async fn too_large_and_moving_pictures_are_not_read_ahead() {
        let directory = tempdir().unwrap();
        let still = directory.path().join("still.png");
        ::image::RgbaImage::from_pixel(3, 2, ::image::Rgba([1, 2, 3, 255]))
            .save_with_format(&still, ::image::ImageFormat::Png)
            .unwrap();
        let len = std::fs::metadata(&still).unwrap().len();
        let moving = directory.path().join("moving.gif");
        // 一个像素、两帧的动图。
        let frame = [
            b"\x21\xf9\x04\x00\x0a\x00\x00\x00".as_slice(),
            b"\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00",
        ]
        .concat();
        let head = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff";
        std::fs::write(&moving, [head, &frame[..], &frame[..], b"\x3b"].concat()).unwrap();
        let read = |path: &Path, limit| {
            read_ahead(
                path.to_path_buf(),
                limit,
                DecodeBound::FULL,
                None,
                CancellationToken::new(),
                |_| None,
            )
        };
        assert!(read(&still, 0).await.is_ok());
        assert!(read(&still, len).await.is_ok());
        assert!(read(&still, len - 1).await.is_err());
        assert_eq!(read(&moving, 0).await.unwrap_err(), "animated");
    }

    #[tokio::test]
    async fn reuses_provided_placeholder_handle() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("photo.png");
        ::image::RgbaImage::from_pixel(3, 2, ::image::Rgba([1, 2, 3, 255]))
            .save_with_format(&path, ::image::ImageFormat::Png)
            .unwrap();
        let placeholder_handle = Picture::from_rgba(1, 1, vec![0, 0, 0, 255]);
        let provided = placeholder_handle.clone();

        let preview = load_original_image_preview(
            path,
            DecodeBound::FULL,
            CancellationToken::new(),
            Some(placeholder_handle),
            None,
        )
        .await
        .unwrap();
        let OriginalImagePreview::Raster {
            placeholder_handle, ..
        } = preview
        else {
            panic!("PNG must load as a raster preview");
        };

        assert_eq!(placeholder_handle, provided);
    }

    #[tokio::test]
    async fn loads_jpeg_as_full_raster_dimensions() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("photo.jpg");
        let source = ::image::RgbImage::from_fn(4, 3, |x, y| ::image::Rgb([x as u8, y as u8, 11]));
        source
            .save_with_format(&path, ::image::ImageFormat::Jpeg)
            .unwrap();

        let preview = load_original_image_preview(
            path,
            DecodeBound::FULL,
            CancellationToken::new(),
            None,
            None,
        )
        .await
        .unwrap();
        let OriginalImagePreview::Raster { width, height, .. } = preview else {
            panic!("JPEG must load as a raster preview");
        };
        assert_eq!((width, height), (4, 3));
    }

    #[tokio::test]
    async fn loads_svg_as_a_screen_sized_render() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("vector.svg");
        std::fs::write(
            &path,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="7" height="5"><rect width="7" height="5" fill="red"/></svg>"#,
        )
        .unwrap();

        let preview = load_original_image_preview(
            path,
            DecodeBound::FULL,
            CancellationToken::new(),
            None,
            None,
        )
        .await
        .unwrap();
        let OriginalImagePreview::Svg {
            base_handle, info, ..
        } = preview
        else {
            panic!("SVG must load as an SVG preview");
        };
        assert_eq!((info.width, info.height), (7.0, 5.0));
        assert!(info.has_intrinsic_size);
        assert!(matches!(base_handle, Picture::Decoded(_)));

        let no_size_path = directory.path().join("viewbox-only.svg");
        std::fs::write(
            &no_size_path,
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 7 5"><rect width="7" height="5"/></svg>"#,
        )
        .unwrap();
        let no_size = load_original_image_preview(
            no_size_path,
            DecodeBound::FULL,
            CancellationToken::new(),
            None,
            None,
        )
        .await
        .unwrap();
        let OriginalImagePreview::Svg { info, .. } = no_size else {
            panic!("viewBox-only SVG must load as SVG preview");
        };
        assert!(!info.has_intrinsic_size);
    }

    /// 放大后要的那块渲染的就是那部分：左红右蓝的图只要右半边，出来全蓝，像素数就是要的。
    #[tokio::test]
    async fn the_svg_session_renders_only_the_asked_region() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("halves.svg");
        std::fs::write(
            &path,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="10" fill="red"/><rect x="10" width="10" height="10" fill="blue"/></svg>"#,
        )
        .unwrap();
        let preview = load_original_image_preview(
            path,
            DecodeBound::within(64, 64),
            CancellationToken::new(),
            None,
            None,
        )
        .await
        .unwrap();
        let OriginalImagePreview::Svg { session, .. } = preview else {
            panic!("SVG must load as an SVG preview");
        };

        let pixels = session
            .0
            .lock()
            .await
            .render(
                sandboxed_decoding::protocol::SvgView {
                    x: 10.0,
                    y: 0.0,
                    width: 10.0,
                    height: 10.0,
                },
                sandboxed_decoding::protocol::PixelSize {
                    width: 40,
                    height: 40,
                },
            )
            .await
            .unwrap();

        assert_eq!((pixels.width(), pixels.height()), (40, 40));
        assert!(pixels
            .as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| *pixel == [0, 0, 255, 255]));
    }

    #[tokio::test]
    async fn loads_exif_rotated_jpeg_with_renderer_dimensions() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("rotated.jpg");
        write_exif_rotated_jpeg(&path, 4, 2);

        let preview = load_original_image_preview(
            path,
            DecodeBound::FULL,
            CancellationToken::new(),
            None,
            None,
        )
        .await
        .unwrap();
        let OriginalImagePreview::Raster {
            placeholder_handle,
            width,
            height,
            ..
        } = preview
        else {
            panic!("JPEG must load as a raster preview");
        };

        assert_eq!((width, height), (2, 4));
        let (placeholder_width, placeholder_height) = pixel_size(&placeholder_handle);
        assert!(placeholder_height > placeholder_width);
        assert!(placeholder_width <= ORIGINAL_IMAGE_PLACEHOLDER_MAX_EDGE);
        assert!(placeholder_height <= ORIGINAL_IMAGE_PLACEHOLDER_MAX_EDGE);
    }

    #[tokio::test]
    async fn rejects_invalid_image_source() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("broken.png");
        std::fs::write(&path, b"not an image").unwrap();

        let error = load_original_image_preview(
            path,
            DecodeBound::FULL,
            CancellationToken::new(),
            None,
            None,
        )
        .await
        .expect_err("invalid image must fail");
        assert_eq!(
            error,
            "“broken.png” cannot be opened: it is damaged, or not an image"
        );
    }

    #[tokio::test]
    async fn rejects_png_with_valid_header_and_truncated_pixels() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("truncated.png");
        let source = ::image::RgbaImage::from_fn(32, 32, |x, y| {
            ::image::Rgba([x as u8, y as u8, (x ^ y) as u8, 255])
        });
        source
            .save_with_format(&path, ::image::ImageFormat::Png)
            .unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        let idat_type = bytes
            .windows(4)
            .position(|window| window == b"IDAT")
            .expect("PNG must contain image data");
        let idat_len =
            u32::from_be_bytes(bytes[idat_type - 4..idat_type].try_into().unwrap()) as usize;
        bytes.truncate(idat_type + 4 + idat_len / 2);
        std::fs::write(&path, &bytes).unwrap();
        let decoder = ::image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .unwrap()
            .into_decoder()
            .expect("truncated payload must retain a valid PNG header");
        assert_eq!(decoder.dimensions(), (32, 32));

        let error = load_original_image_preview(
            path,
            DecodeBound::FULL,
            CancellationToken::new(),
            None,
            None,
        )
        .await
        .expect_err("truncated pixel data must fail before reaching the renderer");

        assert_eq!(
            error,
            "“truncated.png” cannot be opened: it is damaged, or not an image"
        );
    }

    #[tokio::test]
    async fn cancelled_load_stops_before_publishing_an_image() {
        let cancellation = CancellationToken::new();
        cancellation.cancel();

        let error = load_original_image_preview(
            PathBuf::from("/workspace/photo.png"),
            DecodeBound::FULL,
            cancellation,
            None,
            None,
        )
        .await
        .expect_err("cancelled original image load must stop");

        assert!(error.contains("cancelled"));
    }

    #[tokio::test]
    #[ignore = "allocates and decodes a real 183 MiB RGBA image; run explicitly"]
    async fn decodes_real_image_above_the_old_128_mib_budget() {
        const WIDTH: u32 = 8_000;
        const HEIGHT: u32 = 6_000;

        let directory = tempdir().unwrap();
        let path = directory.path().join("real-183-mib.png");
        let source =
            ::image::RgbaImage::from_pixel(WIDTH, HEIGHT, ::image::Rgba([17, 34, 51, 255]));
        source
            .save_with_format(&path, ::image::ImageFormat::Png)
            .unwrap();
        drop(source);

        let preview = load_original_image_preview(
            path,
            DecodeBound::FULL,
            CancellationToken::new(),
            None,
            None,
        )
        .await
        .expect("a real 183 MiB decoded RGBA image must pass the decoder budget");
        let OriginalImagePreview::Raster {
            raster_handle,
            placeholder_handle,
            width,
            height,
            ..
        } = preview
        else {
            panic!("PNG must load as a raster preview");
        };

        assert_eq!((width, height), (WIDTH, HEIGHT));
        assert!(matches!(raster_handle, Picture::Decoded(_)));
        let (placeholder_width, placeholder_height) = pixel_size(&placeholder_handle);
        assert!(placeholder_width <= ORIGINAL_IMAGE_PLACEHOLDER_MAX_EDGE);
        assert!(placeholder_height <= ORIGINAL_IMAGE_PLACEHOLDER_MAX_EDGE);
    }

    fn write_exif_rotated_jpeg(path: &Path, width: u32, height: u32) {
        let pixels = vec![127; width as usize * height as usize * 3];
        let mut encoder =
            ::image::codecs::jpeg::JpegEncoder::new(std::fs::File::create(path).unwrap());
        encoder.set_exif_metadata(exif_orientation(6)).unwrap();
        encoder
            .write_image(&pixels, width, height, ::image::ExtendedColorType::Rgb8)
            .unwrap();
    }

    fn exif_orientation(value: u16) -> Vec<u8> {
        vec![
            b'I',
            b'I',
            42,
            0,
            8,
            0,
            0,
            0,
            1,
            0,
            0x12,
            0x01,
            3,
            0,
            1,
            0,
            0,
            0,
            value as u8,
            (value >> 8) as u8,
            0,
            0,
            0,
            0,
            0,
            0,
        ]
    }
}
