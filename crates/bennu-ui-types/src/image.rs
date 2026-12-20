//! 状态机手里的图：解好的像素（缩略图、预览原图）、编码的字节，或者一个文件路径。画的那一层按 [`Id`]
//! 认同一张图，变成自己的图片只做一次。

use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub use bytes::Bytes;

#[derive(Clone, PartialEq, Eq)]
pub enum Handle {
    /// 文件，画的时候才读。
    Path(Id, PathBuf),
    /// 编码的字节（PNG……）。
    Bytes(Id, Bytes),
    /// 解好的 RGBA 像素，`width × height × 4` 字节。
    Rgba {
        id: Id,
        width: u32,
        height: u32,
        pixels: Bytes,
    },
}

impl Handle {
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self::Path(Id::path(&path), path)
    }

    pub fn from_bytes(bytes: impl Into<Bytes>) -> Self {
        Self::Bytes(Id::unique(), bytes.into())
    }

    pub fn from_rgba(width: u32, height: u32, pixels: impl Into<Bytes>) -> Self {
        Self::Rgba {
            id: Id::unique(),
            width,
            height,
            pixels: pixels.into(),
        }
    }

    pub fn id(&self) -> Id {
        match self {
            Self::Path(id, _) | Self::Bytes(id, _) | Self::Rgba { id, .. } => *id,
        }
    }
}

impl fmt::Debug for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(id, path) => write!(f, "Path({id:?}, {path:?})"),
            Self::Bytes(id, _) => write!(f, "Bytes({id:?}, ...)"),
            Self::Rgba {
                id, width, height, ..
            } => write!(f, "Pixels({id:?}, {width} * {height})"),
        }
    }
}

/// 认同一张图：每次建的像素、字节各不一样；同一个路径一样。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(Inner);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Inner {
    Unique(u64),
    Path(u64),
}

impl Id {
    fn unique() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(Inner::Unique(NEXT.fetch_add(1, Ordering::Relaxed)))
    }

    fn path(path: &Path) -> Self {
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        Self(Inner::Path(hasher.finish()))
    }
}

#[cfg(test)]
mod tests {
    use super::Handle;

    #[test]
    #[allow(clippy::disallowed_methods, reason = "只比编号，不读文件")]
    fn each_picture_is_its_own_but_a_path_is_always_the_same() {
        let first = Handle::from_rgba(1, 1, vec![0; 4]);
        let second = Handle::from_rgba(1, 1, vec![0; 4]);
        assert_ne!(first.id(), second.id());
        assert_eq!(first.id(), first.clone().id());
        assert_eq!(
            Handle::from_path("/tmp/a.png").id(),
            Handle::from_path("/tmp/a.png").id()
        );
    }
}
