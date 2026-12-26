use std::ffi::OsString;
use std::path::{Path, PathBuf};

use std::os::unix::ffi::{OsStrExt, OsStringExt};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "encoding", rename_all = "snake_case")]
pub enum StoredPath {
    UnixBytes { bytes: Vec<u8> },
    Utf8 { value: String },
}

impl StoredPath {
    pub fn from_path(path: &Path) -> Self {
        Self::UnixBytes {
            bytes: path.as_os_str().as_bytes().to_vec(),
        }
    }

    pub fn to_path_buf(&self) -> PathBuf {
        match self {
            Self::UnixBytes { bytes } => PathBuf::from(OsString::from_vec(bytes.clone())),
            Self::Utf8 { value } => PathBuf::from(value),
        }
    }
}
