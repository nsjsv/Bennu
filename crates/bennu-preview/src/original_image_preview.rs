use std::path::{Path, PathBuf};

use file_core::image_decode::{decode_image, DecodeBound};
use file_core::{ImageKind, RasterSource};
use iced::widget::{image as iced_image, svg};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

/// 解原图（整张或切块）一次只解一张：几张超大图同时解会叠出几倍的内存。
pub(crate) static ORIGINAL_IMAGE_DECODE_SEMAPHORE: Semaphore = Semaphore::const_new(1);
const ORIGINAL_IMAGE_PLACEHOLDER_MAX_EDGE: u32 = 512;

/// 读图片尺寸失败：没装 ffmpeg 要显示安装命令，其余只显示原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageProbeError {
    FfmpegMissing,
    Failed(String),
}

/// 打开图片前先看的：转正后的尺寸、是不是动图（GIF/WebP/APNG 有两帧以上，按动图播）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageProbe {
    pub width: u32,
    pub height: u32,
    pub animated: bool,
}

pub async fn probe_image(path: PathBuf) -> Result<ImageProbe, ImageProbeError> {
    let animation_path = path.clone();
    let animated = tokio::task::spawn_blocking(move || {
        crate::animated_image_preview::is_animated_image(&animation_path)
    });
    let (width, height) =
        thumbnails::load_image_dimensions(path)
            .await
            .map_err(|error| match error {
                thumbnails::ThumbnailError::DecodeImage {
                    source: file_core::image_decode::ImageDecodeError::FfmpegMissing,
                    ..
                } => ImageProbeError::FfmpegMissing,
                error => ImageProbeError::Failed(error.to_string()),
            })?;
    Ok(ImageProbe {
        width,
        height,
        animated: animated.await.unwrap_or(false),
    })
}

#[derive(Debug, Clone)]
pub enum OriginalImagePreview {
    Raster {
        raster_handle: iced_image::Handle,
        placeholder_handle: iced_image::Handle,
        /// 转正后的原图大小；解出来的像素可能小一些（`pixel_width`）。
        width: u32,
        height: u32,
        pixel_width: u32,
        has_alpha: bool,
    },
    Svg {
        handle: svg::Handle,
        width: u32,
        height: u32,
        has_intrinsic_size: bool,
    },
}

/// 解原图时顺带存的那一档缩略图（见 `thumbnails::store_decoded_thumbnail`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewThumbnailStore {
    pub cache_dir: PathBuf,
    pub request: thumbnails::ThumbnailRequest,
}

/// `bound`：按屏幕大小解（放大到超过它时再用 `DecodeBound::FULL` 解一次原图）。
pub async fn load_original_image_preview(
    path: PathBuf,
    bound: DecodeBound,
    cancellation: CancellationToken,
    placeholder_handle: Option<iced_image::Handle>,
    thumbnail: Option<PreviewThumbnailStore>,
) -> Result<OriginalImagePreview, String> {
    let permit = tokio::select! {
        _ = cancellation.cancelled() => return Err(original_image_preview_cancelled(&path)),
        permit = ORIGINAL_IMAGE_DECODE_SEMAPHORE.acquire() => permit
            .map_err(|_| "original image decoder is unavailable".to_owned())?,
    };
    let error_path = path.clone();
    let decode_cancellation = cancellation.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        load_original_image_preview_blocking(
            &path,
            bound,
            &decode_cancellation,
            placeholder_handle,
            thumbnail,
        )
    })
    .await
    .map_err(|error| {
        format!("could not join original image preview task for {error_path:?}: {error}")
    })?;
    drop(permit);
    outcome
}

fn load_original_image_preview_blocking(
    path: &Path,
    bound: DecodeBound,
    cancellation: &CancellationToken,
    placeholder_handle: Option<iced_image::Handle>,
    thumbnail: Option<PreviewThumbnailStore>,
) -> Result<OriginalImagePreview, String> {
    if cancellation.is_cancelled() {
        return Err(original_image_preview_cancelled(path));
    }
    // 名字认不出类型、但用户在设置里加了后缀的，按普通像素图试。
    let source = match file_core::media_by_name(path).image_kind() {
        Some(ImageKind::Vector) => return load_svg_preview(path, cancellation),
        Some(ImageKind::Raster(source)) => source,
        None => RasterSource::Picture,
    };
    // 缩略图记的源文件版本在解码之前读：解码途中文件变了，存下的这份下次对不上、会重做。
    let thumbnail = thumbnail.and_then(|target| {
        let metadata = std::fs::metadata(path).ok()?;
        let facts = thumbnails::ThumbnailSourceMetadata {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        };
        Some((target, facts))
    });
    let decoded = decode_image(path, source, bound)
        .map_err(|error| format!("could not decode original image {path:?}: {error}"))?;
    if cancellation.is_cancelled() {
        return Err(original_image_preview_cancelled(path));
    }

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
    let placeholder_handle = placeholder_handle.unwrap_or_else(|| {
        let (placeholder_width, placeholder_height) = DecodeBound::within(
            ORIGINAL_IMAGE_PLACEHOLDER_MAX_EDGE,
            ORIGINAL_IMAGE_PLACEHOLDER_MAX_EDGE,
        )
        .fit(raster.width(), raster.height());
        let placeholder =
            ::image::imageops::thumbnail(&raster, placeholder_width, placeholder_height);
        iced_image::Handle::from_rgba(
            placeholder.width(),
            placeholder.height(),
            placeholder.into_raw(),
        )
    });

    Ok(OriginalImagePreview::Raster {
        pixel_width: raster.width(),
        raster_handle: iced_image::Handle::from_rgba(
            raster.width(),
            raster.height(),
            raster.into_raw(),
        ),
        placeholder_handle,
        width,
        height,
        has_alpha: decoded.has_alpha,
    })
}

fn load_svg_preview(
    path: &Path,
    cancellation: &CancellationToken,
) -> Result<OriginalImagePreview, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("could not read original image {path:?}: {error}"))?;
    let has_intrinsic_size = svg_has_intrinsic_pixel_size(&bytes);
    let tree = resvg::usvg::Tree::from_data(&bytes, &resvg::usvg::Options::default())
        .map_err(|error| format!("could not parse original SVG {path:?}: {error}"))?;
    if cancellation.is_cancelled() {
        return Err(original_image_preview_cancelled(path));
    }
    let size = tree.size();
    Ok(OriginalImagePreview::Svg {
        handle: svg::Handle::from_memory(bytes),
        width: size.width().round().max(1.0) as u32,
        height: size.height().round().max(1.0) as u32,
        has_intrinsic_size,
    })
}

fn svg_has_intrinsic_pixel_size(bytes: &[u8]) -> bool {
    let Ok(source) = std::str::from_utf8(bytes) else {
        return false;
    };
    let Ok(document) = roxmltree::Document::parse(source) else {
        return false;
    };
    let root = document.root_element();
    let Some(width) = root.attribute("width") else {
        return false;
    };
    let Some(height) = root.attribute("height") else {
        return false;
    };
    svg_length_is_intrinsic(width) && svg_length_is_intrinsic(height)
}

fn svg_length_is_intrinsic(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && !value.ends_with('%')
        && !value.eq_ignore_ascii_case("auto")
        && !value.eq_ignore_ascii_case("inherit")
}

fn original_image_preview_cancelled(path: &Path) -> String {
    format!("original image preview cancelled for {path:?}")
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use ::image::ImageDecoder;

    use super::*;
    use ::image::ImageEncoder;
    use iced::advanced::svg::Data;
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
        assert!(matches!(
            raster_handle,
            iced_image::Handle::Rgba {
                width: 3,
                height: 2,
                ..
            }
        ));
        assert!(matches!(
            placeholder_handle,
            iced_image::Handle::Rgba { .. }
        ));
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

    #[tokio::test]
    async fn reuses_provided_placeholder_handle() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("photo.png");
        ::image::RgbaImage::from_pixel(3, 2, ::image::Rgba([1, 2, 3, 255]))
            .save_with_format(&path, ::image::ImageFormat::Png)
            .unwrap();
        let placeholder_handle = iced_image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255]);
        let placeholder_id = placeholder_handle.id();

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

        assert_eq!(placeholder_handle.id(), placeholder_id);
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
    async fn loads_svg_from_source_bytes_without_rasterizing() {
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
            handle,
            width,
            height,
            has_intrinsic_size,
        } = preview
        else {
            panic!("SVG must retain an SVG handle");
        };
        assert_eq!((width, height), (7, 5));
        assert!(has_intrinsic_size);
        assert!(matches!(handle.data(), Data::Bytes(_)));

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
        let OriginalImagePreview::Svg {
            has_intrinsic_size, ..
        } = no_size
        else {
            panic!("viewBox-only SVG must load as SVG preview");
        };
        assert!(!has_intrinsic_size);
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
        let (placeholder_width, placeholder_height) = match placeholder_handle {
            iced_image::Handle::Rgba { width, height, .. } => (width, height),
            _ => panic!("decoded placeholder must be an RGBA handle"),
        };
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
        assert!(error.contains("original image"));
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

        assert!(error.contains("could not decode original image"));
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
        assert!(matches!(raster_handle, iced_image::Handle::Rgba { .. }));
        let (placeholder_width, placeholder_height) = match placeholder_handle {
            iced_image::Handle::Rgba { width, height, .. } => (width, height),
            _ => panic!("decoded placeholder must be an RGBA handle"),
        };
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
