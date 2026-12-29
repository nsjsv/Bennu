use std::path::{Path, PathBuf};

use tokio::fs;

use crate::{FileError, Refusal};

#[derive(Debug, Clone)]
pub(super) enum TransferSourceKind {
    RegularFile,
    Directory,
    SymbolicLink { target: PathBuf },
}

#[derive(Debug, Clone)]
pub(super) struct TransferSourceObject {
    pub(super) kind: TransferSourceKind,
    pub(super) metadata: std::fs::Metadata,
}

pub(super) async fn inspect_transfer_source(
    path: &Path,
) -> Result<TransferSourceObject, FileError> {
    let metadata = fs::symlink_metadata(path)
        .await
        .map_err(|source| FileError::Metadata {
            path: path.to_path_buf(),
            source,
        })?;
    let file_type = metadata.file_type();

    let kind = if file_type.is_file() {
        TransferSourceKind::RegularFile
    } else if file_type.is_dir() {
        TransferSourceKind::Directory
    } else if file_type.is_symlink() {
        let target = fs::read_link(path)
            .await
            .map_err(|source| FileError::Metadata {
                path: path.to_path_buf(),
                source,
            })?;
        TransferSourceKind::SymbolicLink { target }
    } else {
        return Err(FileError::Refused {
            path: path.to_path_buf(),
            reason: Refusal::SpecialFile,
        });
    };

    Ok(TransferSourceObject { kind, metadata })
}
