//! 不覆盖的改名：优先用 `renameat2(RENAME_NOREPLACE)`，不支持时由共享入口回退。

use std::io;
use std::path::Path;

#[derive(Debug)]
pub enum NoReplaceRenameError {
    TargetExists,
    CrossDevice,
    Unsupported(io::Error),
    Failed(io::Error),
}

impl NoReplaceRenameError {
    pub fn into_io_error(self) -> io::Error {
        match self {
            Self::TargetExists => io::Error::new(io::ErrorKind::AlreadyExists, "target exists"),
            Self::CrossDevice => io::Error::new(
                io::ErrorKind::CrossesDevices,
                "source and target are on different filesystems",
            ),
            Self::Unsupported(source) | Self::Failed(source) => source,
        }
    }
}

#[cfg(target_os = "linux")]
pub fn rename_noreplace(from: &Path, to: &Path) -> Result<(), NoReplaceRenameError> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};
    use rustix::io::Errno;

    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(|error| match error {
        Errno::EXIST => NoReplaceRenameError::TargetExists,
        Errno::XDEV => NoReplaceRenameError::CrossDevice,
        Errno::NOSYS | Errno::INVAL | Errno::OPNOTSUPP => {
            NoReplaceRenameError::Unsupported(error.into())
        }
        _ => NoReplaceRenameError::Failed(error.into()),
    })
}

#[cfg(not(target_os = "linux"))]
pub fn rename_noreplace(_from: &Path, _to: &Path) -> Result<(), NoReplaceRenameError> {
    Err(NoReplaceRenameError::Unsupported(io::Error::new(
        io::ErrorKind::Unsupported,
        "safe no-replace rename requires Linux",
    )))
}
