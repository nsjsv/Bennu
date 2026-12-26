//! 文件操作做完以后，做出来的（副本、动作的结果、任务行「打开所在位置」的）选中，焦点落在最后一个上；新建的
//! 列出来了就改名。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::app::FileBrowser;
use crate::model::{AwaitedEntries, Message};
use crate::task::Task;

impl FileBrowser {
    /// 选中 `results` 里活动标签看得见的，焦点落在最后一个上；一个都看不见就什么都不动。正在改名的不打断。
    pub(in crate::app) fn select_results(&mut self, results: Arc<[PathBuf]>) -> Task<Message> {
        if self.renaming.is_some() {
            return Task::none();
        }
        self.tab_mut().awaited = Some(AwaitedEntries::Select(results));
        self.look_for_awaited_entries()
    }

    /// 新建好的 `path` 列出来了就改名。正在改别的名字的不打断；建在看不见的地方（做的时候换去了别处、一下建了几层）
    /// 的不等，不然以后走到那里会突然改起名来。
    pub(in crate::app) fn rename_when_listed(&mut self, path: PathBuf) {
        let tab = self.tab_mut();
        let shown = path.parent().is_some_and(|folder| {
            tab.expanded_directories.contains_key(folder)
                || tab.current_directory() == Some(folder)
                || tab.location.administrator_directory() == Some(folder)
        });
        if shown && self.renaming.is_none() {
            self.tab_mut().awaited = Some(AwaitedEntries::Rename(path));
        }
    }

    /// 列表读好了：等着的列出来了没有。正在读、在重读的先不找：这时来的变化都排着队，做出来的一个也还没列出来。
    pub(in crate::app) fn look_for_awaited_entries(&mut self) -> Task<Message> {
        let results = match &self.tab().awaited {
            Some(AwaitedEntries::Rename(path)) => {
                let path = path.clone();
                return match self.entry_for_path(&path) {
                    Some(_) => self.begin_rename(path),
                    None => Task::none(),
                };
            }
            Some(AwaitedEntries::Select(results)) => results.clone(),
            None => return Task::none(),
        };
        let tab = self.tab_mut();
        if tab.directory_collection_phase.scan_in_flight() {
            return Task::none();
        }
        tab.awaited = None;
        // 不在显示着的文件夹里的不选：做的时候换去了别处，焦点落在看不见的那几个上，接着按删除键删的就是它们。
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
