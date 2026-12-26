use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use super::{outermost_paths, OperationTargets};

/// 一批要动的文件的路径。几万个的取出来要一阵：先给出去、在后台取，谁先要谁等它取好。
#[derive(Debug, Clone)]
pub(crate) struct PreparedPaths(Arc<LazyLock<Vec<PathBuf>, PreparePaths>>);

type PreparePaths = Box<dyn FnOnce() -> Vec<PathBuf> + Send>;

impl PreparedPaths {
    fn later(prepare: impl FnOnce() -> Vec<PathBuf> + Send + 'static) -> Self {
        Self(Arc::new(LazyLock::new(Box::new(prepare))))
    }

    /// 取好了给出来；还没取好的在这里取。
    pub(crate) fn prepared(&self) -> &[PathBuf] {
        &self.0
    }
}

/// 装着它的文件夹也在里面的不单独算。
impl From<OperationTargets> for PreparedPaths {
    fn from(targets: OperationTargets) -> Self {
        Self::later(move || outermost_paths(targets.paths()))
    }
}

impl From<Vec<PathBuf>> for PreparedPaths {
    fn from(paths: Vec<PathBuf>) -> Self {
        Self::later(move || paths)
    }
}
