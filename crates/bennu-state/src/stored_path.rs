use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::ffi::{OsStrExt, OsStringExt};
#[cfg(windows)]
use std::os::windows::ffi::{OsStrExt, OsStringExt};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "encoding", rename_all = "snake_case")]
pub enum StoredPath {
    #[cfg(unix)]
    UnixBytes {
        bytes: Vec<u8>,
    },
    #[cfg(windows)]
    WindowsWide {
        units: Vec<u16>,
    },
    Utf8 {
        value: String,
    },
}

impl StoredPath {
    pub fn from_path(path: &Path) -> Self {
        #[cfg(unix)]
        {
            Self::UnixBytes {
                bytes: path.as_os_str().as_bytes().to_vec(),
            }
        }

        #[cfg(windows)]
        {
            return Self::WindowsWide {
                units: path.as_os_str().encode_wide().collect(),
            };
        }

        #[cfg(not(any(unix, windows)))]
        {
            Self::Utf8 {
                value: path.to_string_lossy().into_owned(),
            }
        }
    }

    pub fn to_path_buf(&self) -> PathBuf {
        match self {
            #[cfg(unix)]
            Self::UnixBytes { bytes } => PathBuf::from(OsString::from_vec(bytes.clone())),
            #[cfg(windows)]
            Self::WindowsWide { units } => PathBuf::from(OsString::from_wide(units)),
            Self::Utf8 { value } => PathBuf::from(value),
        }
    }
}
