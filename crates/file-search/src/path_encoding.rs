use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(tag = "encoding", rename_all = "snake_case")]
enum WirePath {
    UnixBytes { bytes: Vec<u8> },
}

fn wire_path(path: &Path) -> WirePath {
    WirePath::UnixBytes {
        bytes: storage_bytes(path),
    }
}

fn path_from_wire(encoded: WirePath) -> PathBuf {
    match encoded {
        WirePath::UnixBytes { bytes } => path_from_storage(bytes),
    }
}

pub fn storage_bytes(path: &Path) -> Vec<u8> {
    path.as_os_str().as_bytes().to_vec()
}

pub fn path_from_storage(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes))
}

pub mod serde_path {
    use super::*;

    pub fn serialize<S>(path: &Path, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        wire_path(path).serialize(serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<PathBuf, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(path_from_wire(WirePath::deserialize(deserializer)?))
    }
}

pub mod serde_path_vec {
    use super::*;

    pub fn serialize<S>(paths: &[PathBuf], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        paths
            .iter()
            .map(|path| wire_path(path))
            .collect::<Vec<_>>()
            .serialize(serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<PathBuf>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Vec::<WirePath>::deserialize(deserializer)?
            .into_iter()
            .map(path_from_wire)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct PathList {
        #[serde(with = "serde_path_vec")]
        paths: Vec<PathBuf>,
    }

    #[test]
    fn path_vector_wire_format_preserves_non_utf8_bytes() {
        let original = PathList {
            paths: vec![PathBuf::from(OsString::from_vec(
                b"/tmp/root-\x80".to_vec(),
            ))],
        };

        let encoded = serde_json::to_vec(&original).unwrap();
        let decoded = serde_json::from_slice::<PathList>(&encoded).unwrap();

        assert_eq!(decoded, original);
    }
}
