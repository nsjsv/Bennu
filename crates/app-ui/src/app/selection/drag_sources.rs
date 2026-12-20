//! 拖的是哪些项：按下时还没定（看此刻的选中），拖起来那一刻定成 `DraggedPaths`。拖动中每帧、每次
//! 悬停都要问的事（有没有某项、几项、是不是空操作）在这里回答，不随拖动项数变慢。

use std::path::{Path, PathBuf};

use super::super::FileBrowser;
use crate::model::{FileDragSources};

impl FileBrowser {

    pub(crate) fn drag_sources_contain(&self, sources: &FileDragSources, _path: &Path) -> bool {
        match *sources {}
    }

    pub(crate) fn drag_sources_len(&self, sources: &FileDragSources) -> usize {
        match *sources {}
    }

    /// 拖动的项，按显示顺序（落地、交给系统拖放时用，一次性的）。
    pub(crate) fn drag_source_paths(&self, sources: &FileDragSources) -> Vec<PathBuf> {
        match *sources {}
    }

}
