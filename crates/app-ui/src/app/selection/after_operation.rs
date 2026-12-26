//! 文件操作做完以后，做出来的（副本、动作的结果、任务行「打开所在位置」的）选中，焦点落在最后一个上。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::app::FileBrowser;
use crate::model::Message;
use crate::task::Task;

impl FileBrowser {
    /// 选中 `results` 里活动标签看得见的，焦点落在最后一个上；一个都看不见就什么都不动。列表还在读的，读好了再选。
    ///
    /// 不在显示着的文件夹里的不选：做的时候换去了别处，焦点落在看不见的那几个上，接着按删除键删的就是它们。
    pub(in crate::app) fn select_results(&mut self, results: Arc<[PathBuf]>) -> Task<Message> {
        let tab = self.tab_mut();
        if tab.directory_collection_phase.is_discovering() {
            tab.awaited_results = Some(results);
            return Task::none();
        }
        let opened = tab.expanded_directories.iter();
        let opened = opened.filter(|(_, folder)| folder.status.has_listing());
        let shown: HashSet<&Path> = tab
            .current_directory()
            .into_iter()
            .chain(opened.map(|(folder, _)| folder.as_path()))
            .collect();
        let seen: Vec<PathBuf> = (results.iter())
            .filter(|path| path.parent().is_some_and(|folder| shown.contains(folder)))
            .cloned()
            .collect();
        if let (Some(first), Some(last)) = (seen.first().cloned(), seen.last().cloned()) {
            tab.selected_paths = seen.into_iter().collect();
            tab.selection_anchor = Some(first);
            self.pending_keyboard_column_focus = None;
            self.focus_path(last);
        }
        Task::none()
    }
}
