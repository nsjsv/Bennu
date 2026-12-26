use std::io;
use std::path::{Path, PathBuf};

use tokio::fs;
use tokio::io::AsyncWriteExt;

use crate::FileError;

mod batch_rename;
mod convert;
mod copy;
mod copy_verification;
mod entry_creation;
mod entry_gathering;
mod entry_moves;
#[cfg(test)]
mod fake_entry_filesystem;
mod metadata_loss;
#[cfg(test)]
mod scripted_pacer;
mod symbolic_links;
pub use convert::{
    available_conversion_encoders, convert_file_with_controls, copy_without_photo_location,
    image_long_edge, locate_media_tool, media_facts, preview_conversion, AudioChannelSpec,
    AudioEncoder, AudioTargetFormat, Carry, ChromaSampling, ColorRange, ColorSpace,
    ConversionEncoderAvailability, ConversionPreview, ConversionQualityPreset, ConversionRequest,
    ConversionTarget, ConvertedFile, Crop, Deinterlace, Dimensions, EncodeTuning, ExtraArgs,
    ExtraArgsError, FastStart, FilterStrength, Flip, FrameHandling, ImageCompression,
    ImageTargetFormat, JpegScan, Loudness, MediaEdits, MediaFacts, OutputLocation, Passes, PhotoLocationCopy,
    PhotoMetadata, QualitySpec, RateControl, ResizeSpec, Scaler, ToneMap, TrackChoice, TrimRange,
    VideoEncoder, VideoEncoderTraits, VideoRotation, VideoSound, VideoTargetFormat,
};
mod entry_removal;
mod rename_noreplace;
pub(crate) use entry_moves::{
    move_to_available_name, move_without_replacing, SystemEntryFilesystem,
};
pub use entry_removal::refuse_mounts_inside;
pub(crate) use entry_removal::remove_entry_blocking;
pub(crate) use rename_noreplace::NoReplaceRenameError;
mod transfer_metadata;
pub(crate) use transfer_metadata::carry_over_attributes_and_access;
mod transfer_object;
mod transfer_strategy;
mod transfer_survey;
pub use batch_rename::{batch_rename_paths, BatchRenameItem, CompletedBatchRename};
pub use copy::{
    copy_path, copy_path_with_options, move_path_with_options, CopiedTarget, CopyProgress,
    FileOperationControls, FileOperationRunState, FileTransferOptions, MovedSources,
    ProgressSender, StoppedTransfer, TransferConflictStrategy, WrittenFilesystems,
};
pub use entry_creation::{
    create_directory_at_available_name, create_empty_file_at_available_name,
    create_file_with_contents_at_available_name,
};
pub use entry_gathering::{
    create_directory_tree, gather_entries_into_new_directory, restore_gathered_entries,
    CreatedDirectoryTree, EntryMove, EntryStepPacer, GatheredEntries, RestoredGatheredEntries,
};
pub use entry_moves::{rename_entry, rename_to_free_name, LeftoverEntry, UnrestoredEntry};
pub use metadata_loss::{
    MetadataKind, MetadataLossSample, MetadataLossSummary, METADATA_LOSS_SAMPLE_LIMIT,
};
pub use symbolic_links::{create_symbolic_links, SymbolicLinkRequest};
pub use transfer_strategy::{
    copy_regular_file_payload, ficlone_supported, PayloadCopyOutcome, PayloadCopyStrategy,
    RegularFilePayloadCopy, TransferStrategyEngine,
};
pub use transfer_survey::{
    SpaceShortage, TransferOperation, TransferRequest, TransferSurvey, TransferTally,
};

/// 一串同步文件系统调用整个放进线程池跑一趟：逐个 `tokio::fs` 调用各走一趟，
/// 小文件上线程往返比系统调用本身还贵。
pub(crate) async fn run_blocking<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, FileError> + Send + 'static,
) -> Result<T, FileError> {
    match tokio::task::spawn_blocking(operation).await {
        Ok(result) => result,
        Err(join_error) if join_error.is_panic() => {
            std::panic::resume_unwind(join_error.into_panic())
        }
        // 阻塞任务只会在运行时关闭时被取消。
        Err(_) => Err(FileError::ApplicationStopping),
    }
}

pub async fn create_directory(path: impl AsRef<Path>) -> Result<PathBuf, FileError> {
    let path = path.as_ref().to_path_buf();
    fs::create_dir(&path)
        .await
        .map_err(|source| FileError::CreateDirectory {
            path: path.clone(),
            source,
        })?;
    Ok(path)
}

pub async fn create_empty_file(path: impl AsRef<Path>) -> Result<PathBuf, FileError> {
    let path = path.as_ref().to_path_buf();
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .await
        .map_err(|source| FileError::CreateFile {
            path: path.clone(),
            source,
        })?;
    Ok(path)
}

pub async fn create_file_with_contents(
    path: impl AsRef<Path>,
    contents: impl AsRef<[u8]>,
) -> Result<PathBuf, FileError> {
    let path = path.as_ref().to_path_buf();
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .await
        .map_err(|source| FileError::CreateFile {
            path: path.clone(),
            source,
        })?;
    file.write_all(contents.as_ref())
        .await
        .map_err(|source| FileError::CreateFile {
            path: path.clone(),
            source,
        })?;
    file.flush().await.map_err(|source| FileError::CreateFile {
        path: path.clone(),
        source,
    })?;
    Ok(path)
}

pub async fn delete_path_permanently(path: impl AsRef<Path>) -> Result<(), FileError> {
    let path = path.as_ref().to_path_buf();
    run_blocking(move || {
        remove_entry_blocking(&path).map_err(|source| FileError::Delete { path, source })
    })
    .await
}

/// 暂存位置（`.part`）里的路径换到它最终的位置；不在 `staged_root` 下的原样返回。
fn rebased_path(path: PathBuf, staged_root: &Path, final_root: &Path) -> PathBuf {
    match path.strip_prefix(staged_root) {
        Ok(relative) if relative.as_os_str().is_empty() => final_root.to_path_buf(),
        Ok(relative) => final_root.join(relative),
        Err(_) => path,
    }
}

fn already_exists_error() -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, "target already exists")
}

#[cfg(test)]
mod tests {
    use super::*;

    use tempfile::tempdir;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn copy_keep_both_uses_next_available_path() {
        let directory = tempdir().unwrap();
        let source = directory.path().join("source.txt");
        let target = directory.path().join("target.txt");
        let target_numbered_2 = directory.path().join("target 2.txt");
        let target_numbered_3 = directory.path().join("target 3.txt");

        fs::write(&source, b"new").await.unwrap();
        fs::write(&target, b"old").await.unwrap();
        fs::write(&target_numbered_2, b"old copy").await.unwrap();

        copy_path_with_options(
            &source,
            &target,
            FileTransferOptions::running(CancellationToken::new())
                .with_conflict_strategy(TransferConflictStrategy::KeepBoth),
        )
        .await
        .unwrap();

        assert_eq!(fs::read(&target).await.unwrap(), b"old");
        assert_eq!(fs::read(&target_numbered_2).await.unwrap(), b"old copy");
        assert_eq!(fs::read(&target_numbered_3).await.unwrap(), b"new");
    }
}
