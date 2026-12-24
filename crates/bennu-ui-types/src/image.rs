//! 状态机手里的缩略图：缓存里的一个文件。画的那一层按 [`Id`] 认同一张图，解一次就够。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handle {
    id: Id,
    path: PathBuf,
}

impl Handle {
    /// `identity` 一样的是同一张图：文件原地重写了，它得跟着换。
    pub fn new(identity: impl Hash, path: PathBuf) -> Self {
        let mut hasher = DefaultHasher::new();
        identity.hash(&mut hasher);
        Self {
            id: Id(hasher.finish()),
            path,
        }
    }

    pub fn id(&self) -> Id {
        self.id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// 认同一张图。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(u64);
