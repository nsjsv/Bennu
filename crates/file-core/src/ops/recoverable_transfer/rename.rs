use std::path::{Path, PathBuf};

pub(crate) use crate::ops::rename_noreplace::{rename_noreplace, NoReplaceRenameError};

impl NoReplaceRenameError {
    pub(crate) fn into_transfer_error(
        self,
        from: &Path,
        to: &Path,
    ) -> super::RecoverableTransferError {
        super::RecoverableTransferError::SafeRename {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            source: self.into_io_error(),
        }
    }
}

pub fn recovered_name_candidate(path: &Path, sequence: u64) -> PathBuf {
    let mut name = path
        .file_name()
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "recovered".into());
    name.push(format!(".recovered{sequence}"));
    path.with_file_name(name)
}
