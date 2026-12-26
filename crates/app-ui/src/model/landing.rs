//! 复制、移动、粘贴、拖放：拿什么、落到哪个文件夹、以什么身份。

use std::path::PathBuf;

use super::prepared_paths::PreparedPaths;

#[derive(Debug, Clone)]
pub(crate) enum PendingOperation {
    Copy(TransferSources),
    Move(TransferSources),
    /// 在落点建指向它们的链接。
    Link(TransferSources),
}

/// 一批要复制、移动的源，和从哪儿读：以管理员身份看着的文件夹里的要经 admin 后端读。
#[derive(Debug, Clone)]
pub(crate) struct TransferSources {
    pub(crate) paths: PreparedPaths,
    pub(crate) access: desktop_linux::FileAccess,
}

/// 复制、移动、粘贴落到哪个文件夹，以什么身份往里写。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LandingFolder {
    pub(crate) directory: PathBuf,
    pub(crate) access: desktop_linux::FileAccess,
}

impl LandingFolder {
    pub(crate) fn own(directory: PathBuf) -> Self {
        Self {
            directory,
            access: desktop_linux::FileAccess::Own,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileDropPrompt {
    pub(crate) paste_directory: PathBuf,
    /// 以什么身份往里放：拖到以管理员身份看着的文件夹里的以管理员身份。
    pub(crate) access: desktop_linux::FileAccess,
    pub(crate) paths: Vec<PathBuf>,
}
