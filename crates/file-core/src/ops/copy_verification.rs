use std::io;
use std::path::Path;

use tokio::fs;

use crate::FileError;

/// 同步：调用方把它和补元数据放进线程池的同一趟里。
pub(super) fn verify_copied_file(
    from: &Path,
    to: &Path,
    source_metadata: &std::fs::Metadata,
) -> Result<(), FileError> {
    let target_metadata = std::fs::symlink_metadata(to).map_err(|source| FileError::Copy {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        source,
    })?;
    if !target_metadata.file_type().is_file() {
        return Err(copy_verification_error(
            from,
            to,
            "target is not a regular file after copy",
        ));
    }
    if target_metadata.len() != source_metadata.len() {
        return Err(copy_verification_error(
            from,
            to,
            "target file size differs from source after copy",
        ));
    }
    Ok(())
}

pub(super) async fn verify_copied_symbolic_link(
    from: &Path,
    to: &Path,
    expected_target: &Path,
) -> Result<(), FileError> {
    let target_metadata = fs::symlink_metadata(to)
        .await
        .map_err(|source| FileError::Copy {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            source,
        })?;
    if !target_metadata.file_type().is_symlink() {
        return Err(copy_verification_error(
            from,
            to,
            "target is not a symbolic link after copy",
        ));
    }
    let copied_target = fs::read_link(to).await.map_err(|source| FileError::Copy {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        source,
    })?;
    if copied_target != expected_target {
        return Err(copy_verification_error(
            from,
            to,
            "symbolic link target differs from source after copy",
        ));
    }
    Ok(())
}

pub(super) async fn verify_copied_directory(from: &Path, to: &Path) -> Result<(), FileError> {
    let target_metadata = fs::symlink_metadata(to)
        .await
        .map_err(|source| FileError::Copy {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            source,
        })?;
    if !target_metadata.file_type().is_dir() {
        return Err(copy_verification_error(
            from,
            to,
            "target is not a directory after copy",
        ));
    }
    Ok(())
}

fn copy_verification_error(from: &Path, to: &Path, message: &'static str) -> FileError {
    FileError::Copy {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        source: io::Error::new(io::ErrorKind::InvalidData, message),
    }
}

#[cfg(test)]
#[path = "copy/tests.rs"]
mod tests;
