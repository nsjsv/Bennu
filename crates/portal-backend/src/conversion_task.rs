//! 确认前处理文件（会话逻辑见 `picker_session::conversion`）：逐个交给 file-core 的转换引擎、去掉照片
//! 拍摄地点的函数（要缩小的照片先看大不大），进度、结果回到会话；取消按钮停掉在跑的那个。输出放在 Bennu 缓存的一个新子目录里，
//! 开始前清掉一天以前的子目录（缓存，不是用户的文件）。

use file_operations::file_error_text;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use crate::task::Task;
use bennu_localization::tr;
use bennu_ui_types::window;
use file_core::{
    convert_file_with_controls, copy_without_photo_location, image_long_edge,
    ConversionEncoderAvailability, FileError, FileOperationControls, PhotoLocationCopy, ResizeSpec,
};
use futures::SinkExt;
use tokio_util::sync::CancellationToken;

use crate::picker_session::conversion::{
    conversion_cache_root, conversion_request, ConversionOutcome, PendingPreparation,
    PhotoLocation, Preparation, SHRUNK_LONG_EDGE,
};
use crate::picker_session::SessionMessage;
use crate::Message;

/// 这么久以前的转换输出清掉：调用方早该读完了。
const KEEP_CONVERTED_FOR: Duration = Duration::from_secs(24 * 60 * 60);

pub(crate) fn conversion_task(
    window: window::Id,
    pending: Vec<PendingPreparation>,
    encoders: ConversionEncoderAvailability,
    cancel: CancellationToken,
) -> Task<Message> {
    let stream = bennu_ui_types::stream::channel(4, async move |mut output| {
        let report = |message| Message::Session(window, message);
        let outcome = convert_all(
            &conversion_cache_root(),
            pending,
            &encoders,
            cancel,
            |finished| {
                // 进度丢一条无所谓，结果那条用 await 送到。
                let _ = output.try_send(report(SessionMessage::ConversionProgressed { finished }));
            },
        )
        .await;
        let _ = output
            .send(report(SessionMessage::ConversionFinished { outcome }))
            .await;
    });
    Task::run(stream, |message| message)
}

async fn convert_all(
    root: &Path,
    pending: Vec<PendingPreparation>,
    encoders: &ConversionEncoderAvailability,
    cancel: CancellationToken,
    mut progressed: impl FnMut(usize),
) -> ConversionOutcome {
    prune_old_conversions(root).await;
    let output = unique_output_directory(root);
    let controls = FileOperationControls::running(cancel);
    let mut converted = Vec::with_capacity(pending.len());
    for (index, (source, preparation)) in pending.into_iter().enumerate() {
        // 去掉拍摄地点一张很快、中途停不了：在两张之间看取消。
        if controls.cancellation_token().is_cancelled() {
            return ConversionOutcome::Cancelled;
        }
        let name = || {
            source
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        match preparation {
            Preparation::Convert {
                target,
                photo_metadata,
                resize,
            } => {
                let request = conversion_request(
                    source.clone(),
                    target,
                    photo_metadata,
                    resize,
                    &output,
                    encoders,
                );
                match convert_file_with_controls(request, &controls).await {
                    Ok(file) => converted.push((source, file.output)),
                    Err(FileError::Cancelled) => return ConversionOutcome::Cancelled,
                    Err(error) => {
                        return ConversionOutcome::Failed(tr!(
                            "Could not convert %1: %2",
                            name(),
                            error
                        ));
                    }
                }
            }
            Preparation::Photo {
                kind,
                shrink_into,
                location,
            } => {
                // 只缩比长边大的：小图重新编码只会更糊。
                let shrink_into = match shrink_into {
                    Some(target) => match image_long_edge(&source, kind).await {
                        Ok(long_edge) => (long_edge > SHRUNK_LONG_EDGE).then_some(target),
                        Err(error) => {
                            return ConversionOutcome::Failed(tr!(
                                "Could not shrink %1: %2",
                                name(),
                                error
                            ));
                        }
                    },
                    None => None,
                };
                match (shrink_into, location) {
                    (Some(target), _) => {
                        let request = conversion_request(
                            source.clone(),
                            target,
                            location.photo_metadata(),
                            ResizeSpec::LongEdge(SHRUNK_LONG_EDGE),
                            &output,
                            encoders,
                        );
                        match convert_file_with_controls(request, &controls).await {
                            Ok(file) => converted.push((source, file.output)),
                            Err(FileError::Cancelled) => return ConversionOutcome::Cancelled,
                            Err(error) => {
                                return ConversionOutcome::Failed(tr!(
                                    "Could not shrink %1: %2",
                                    name(),
                                    file_error_text(&error)
                                ));
                            }
                        }
                    }
                    (None, PhotoLocation::Remove) => {
                        match copy_without_photo_location(&source, &output).await {
                            Ok(PhotoLocationCopy::NoLocation) => {}
                            Ok(PhotoLocationCopy::Copied(copy)) => converted.push((source, copy)),
                            Err(error) => {
                                return ConversionOutcome::Failed(tr!(
                                    "Could not remove the location from %1: %2",
                                    name(),
                                    file_error_text(&error)
                                ));
                            }
                        }
                    }
                    (None, PhotoLocation::Keep) => {}
                }
            }
        }
        progressed(index + 1);
    }
    ConversionOutcome::Converted(converted)
}

fn unique_output_directory(root: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let millis = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    root.join(format!(
        "{millis}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

async fn prune_old_conversions(root: &Path) {
    let Ok(mut entries) = tokio::fs::read_dir(root).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let old = entry
            .metadata()
            .await
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > KEEP_CONVERTED_FOR);
        if old {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use file_core::{ConversionTarget, ImageTargetFormat, PhotoMetadata};

    #[tokio::test]
    async fn a_png_becomes_a_jpeg_in_a_fresh_cache_directory() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("picture.png");
        let pixels = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 30, 30]));
        pixels.save(&source).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let cancel = CancellationToken::new();
        let outcome = convert_all(
            cache.path(),
            vec![(
                source.clone(),
                Preparation::Convert {
                    target: ConversionTarget::Image(ImageTargetFormat::Jpeg),
                    photo_metadata: PhotoMetadata::Keep,
                    resize: ResizeSpec::Keep,
                },
            )],
            &ConversionEncoderAvailability::unavailable(),
            cancel,
            |_| {},
        )
        .await;
        let ConversionOutcome::Converted(converted) = outcome else {
            panic!("应转换成功：{outcome:?}");
        };
        let (from, to) = &converted[0];
        assert_eq!(from, &source);
        assert_eq!(to.extension().and_then(|ext| ext.to_str()), Some("jpg"));
        let head = std::fs::read(to).unwrap();
        assert_eq!(&head[..3], &[0xFF, 0xD8, 0xFF], "输出应是 JPEG");
        assert!(to.starts_with(cache.path()));
    }

    /// 勾了缩小：比长边大的缩到长边、格式不变；本来就小的原样交出去（不在换掉的里面）。
    #[tokio::test]
    async fn only_photos_larger_than_the_long_edge_are_shrunk() {
        let directory = tempfile::tempdir().unwrap();
        let large = directory.path().join("large.png");
        image::RgbImage::new(SHRUNK_LONG_EDGE * 2, 100)
            .save(&large)
            .unwrap();
        let small = directory.path().join("small.png");
        image::RgbImage::new(100, 100).save(&small).unwrap();
        let shrink = Preparation::Photo {
            kind: file_core::RasterSource::Picture,
            shrink_into: Some(ConversionTarget::Image(ImageTargetFormat::Png)),
            location: PhotoLocation::Keep,
        };
        let cache = tempfile::tempdir().unwrap();
        let outcome = convert_all(
            cache.path(),
            vec![(large.clone(), shrink), (small, shrink)],
            &ConversionEncoderAvailability::unavailable(),
            CancellationToken::new(),
            |_| {},
        )
        .await;
        let ConversionOutcome::Converted(converted) = outcome else {
            panic!("应处理成功：{outcome:?}");
        };
        assert_eq!(converted.len(), 1, "小图不动");
        let (from, to) = &converted[0];
        assert_eq!(from, &large);
        assert_eq!(
            image_long_edge(to, file_core::RasterSource::Picture)
                .await
                .unwrap(),
            SHRUNK_LONG_EDGE
        );
    }

    #[tokio::test]
    async fn a_cancelled_conversion_reports_cancelled() {
        let cancel = CancellationToken::new();
        cancel.cancel();
        let cache = tempfile::tempdir().unwrap();
        let outcome = convert_all(
            cache.path(),
            vec![(
                PathBuf::from("/nonexistent.png"),
                Preparation::Convert {
                    target: ConversionTarget::Image(ImageTargetFormat::Jpeg),
                    photo_metadata: PhotoMetadata::Keep,
                    resize: ResizeSpec::Keep,
                },
            )],
            &ConversionEncoderAvailability::unavailable(),
            cancel,
            |_| {},
        )
        .await;
        assert!(matches!(outcome, ConversionOutcome::Cancelled));
    }
}
