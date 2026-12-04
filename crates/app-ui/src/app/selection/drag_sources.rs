//! 拖的是哪些项：按下时还没定（看此刻的选中），拖起来那一刻定成 `DraggedPaths`。拖动中每帧、每次
//! 悬停都要问的事（有没有某项、几项、是不是空操作）在这里回答，不随拖动项数变慢。

use std::path::{Path, PathBuf};

use super::super::paths;
use super::super::FileBrowser;
use crate::model::{DraggedPaths, FileDragSources};

impl FileBrowser {
    /// 拖动的项里有没有 `path`（还没拖起来时看此刻的选中）。
    pub(crate) fn is_file_drag_source(&self, path: &Path) -> bool {
        self.file_drag
            .as_ref()
            .is_some_and(|file_drag| self.drag_sources_contain(&file_drag.sources, path))
    }

    pub(crate) fn drag_sources_contain(&self, sources: &FileDragSources, path: &Path) -> bool {
        match sources {
            FileDragSources::Fixed(dragged) => dragged.contains(path),
            FileDragSources::PendingSelection => {
                let tab = self.tab();
                if tab.selected_paths.is_empty() {
                    tab.selected.as_deref() == Some(path)
                } else {
                    tab.selected_paths.contains(path)
                }
            }
        }
    }

    pub(crate) fn drag_sources_len(&self, sources: &FileDragSources) -> usize {
        match sources {
            FileDragSources::Fixed(dragged) => dragged.len(),
            FileDragSources::PendingSelection => {
                let tab = self.tab();
                tab.selected_paths
                    .len()
                    .max(usize::from(tab.selected.is_some()))
            }
        }
    }

    /// 拖动的项，按显示顺序（落地、交给系统拖放时用，一次性的）。
    pub(crate) fn drag_source_paths(&self, sources: &FileDragSources) -> Vec<PathBuf> {
        match sources {
            FileDragSources::Fixed(dragged) => dragged.paths().to_vec(),
            FileDragSources::PendingSelection => self.selected_paths_for_operation(),
        }
    }

    /// 拖起来那一刻定下拖的是哪些项，连同拖动中要反复问的事实。
    pub(super) fn fix_drag_sources(&self) -> DraggedPaths {
        self.dragged_paths_of(self.selected_paths_for_operation())
    }

    pub(crate) fn dragged_paths_of(&self, paths: Vec<PathBuf>) -> DraggedPaths {
        let folders = paths
            .iter()
            .filter(|path| {
                self.entry_for_path(path)
                    .is_some_and(|entry| entry.kind() == file_core::FileKind::Directory)
            })
            .count();
        let all_local = paths.iter().all(|path| !self.path_is_remote_mount(path));
        DraggedPaths::new(paths, folders, all_local)
    }

    /// 拖进 `directory` 是不是对每一项都是空操作（源自身、自身子树、已在落点目录）。拖起来以后
    /// 按落点的上级逐级查、再数直接在落点里的项，不逐项比：同一个文件夹里拖来拖去时落点正是源的
    /// 父目录，逐项比要比完全部。
    pub(super) fn every_dragged_move_is_no_op(
        &self,
        sources: &FileDragSources,
        directory: &Path,
    ) -> bool {
        match sources {
            FileDragSources::Fixed(dragged) => {
                let containing_the_target = directory
                    .ancestors()
                    .filter(|ancestor| dragged.contains(ancestor))
                    .count();
                containing_the_target + dragged.count_in(directory) == dragged.len()
            }
            FileDragSources::PendingSelection => self
                .drag_source_paths(sources)
                .iter()
                .all(|source| paths::move_is_no_op(source, directory)),
        }
    }
}
