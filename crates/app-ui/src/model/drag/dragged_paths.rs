//! 拖的是哪些项。
//!
//! 按在一大片选中上可能只是单击：按下时不为它把全部选中项排一遍序，拖的就是此刻的选中（按下以后到
//! 拖起来之前选中不会变）。拖起来那一刻定下一份，连同拖动中每帧、每次悬停都要问的事实（某项在不在
//! 里面、几个文件夹几个文件、能不能建链接）一起算好；之后跳进文件夹、选中变了也不变。原来这些每帧
//! 都把全部拖动的项过一遍，拖 10 万项时拖动本身就卡。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use hashbrown::HashTable;

use crate::model::browser_panes::path_hash;

#[derive(Debug, Clone)]
pub(crate) enum FileDragSources {
    /// 按下了、还没拖起来：拖的是此刻的选中，没有选中时是按下的那一项。
    PendingSelection,
    /// 拖起来那一刻定下的。
    Fixed(DraggedPaths),
}

/// 拖起来那一刻定下的项。
#[derive(Debug, Clone)]
pub(crate) struct DraggedPaths {
    /// 按显示顺序：落地操作、交给系统拖放都按这个顺序。
    paths: Vec<PathBuf>,
    /// 按路径找第几项（只存位置）。
    positions: HashTable<u32>,
    folders: usize,
    files: usize,
    /// 都不在远程挂载上：能建链接。
    all_local: bool,
    /// 父目录 → 其中有几项（通常只有一个父目录）。
    parents: HashMap<PathBuf, usize>,
}

impl DraggedPaths {
    /// `folders` 是其中文件夹的个数，其余算文件。
    pub(crate) fn new(paths: Vec<PathBuf>, folders: usize, all_local: bool) -> Self {
        let mut positions = HashTable::with_capacity(paths.len());
        for (position, path) in paths.iter().enumerate() {
            positions.insert_unique(path_hash(path), position as u32, |&other| {
                path_hash(&paths[other as usize])
            });
        }
        let mut parents: HashMap<PathBuf, usize> = HashMap::new();
        for parent in paths.iter().filter_map(|path| path.parent()) {
            match parents.get_mut(parent) {
                Some(count) => *count += 1,
                None => {
                    parents.insert(parent.to_path_buf(), 1);
                }
            }
        }
        Self {
            files: paths.len().saturating_sub(folders),
            paths,
            positions,
            folders,
            all_local,
            parents,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.paths.len()
    }

    /// 有几项直接在 `directory` 里。
    pub(crate) fn count_in(&self, directory: &Path) -> usize {
        self.parents.get(directory).copied().unwrap_or(0)
    }

    pub(crate) fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub(crate) fn contains(&self, path: &Path) -> bool {
        self.positions
            .find(path_hash(path), |&position| {
                self.paths[position as usize] == path
            })
            .is_some()
    }

    /// （文件夹个数, 文件个数）。
    pub(crate) fn counts(&self) -> (usize, usize) {
        (self.folders, self.files)
    }

    pub(crate) fn all_local(&self) -> bool {
        self.all_local
    }
}
