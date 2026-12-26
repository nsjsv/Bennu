//! 文件操作做完以后，选中和焦点落在哪：做出来的（副本、动作的结果、任务行「打开所在位置」的）选中，移走了的让给下一个。
//! 几万个要逐个按路径找，在后台找好再换上。

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use file_core::DirectoryEntry;

use crate::app::FileBrowser;
use crate::model::{
    release_in_background, AwaitedEntries, BrowserViewMode, DirectoryEntrySnapshot, Message,
    OperationTargets, PathBatch,
};
use crate::task::Task;

/// 要选中的几个，在活动标签显示着的列表里找好了。
#[derive(Debug, Clone)]
pub(crate) struct LocatedResults {
    results: Arc<[PathBuf]>,
    /// 找的时候显示着的几份列表。
    shown: Vec<u64>,
    chosen: Vec<(DirectoryEntrySnapshot, Vec<Range<usize>>)>,
    /// 就在显示着的文件夹里、列表还没来得及放进来的。
    unlisted: Vec<PathBuf>,
    /// 找到的头一个和最后一个；一个都没找到时没有。
    ends: Option<[PathBuf; 2]>,
}

impl LocatedResults {
    /// `shown` 是显示着的文件夹和它们的列表。不在这些文件夹里的不选：做的时候换去了别处，焦点落在看不见的那几个上，
    /// 接着按删除键删的就是它们。
    fn find(results: Arc<[PathBuf]>, shown: Vec<(PathBuf, DirectoryEntrySnapshot)>) -> Self {
        let folders: HashMap<&Path, usize> = shown
            .iter()
            .zip(0..)
            .map(|((folder, _), index)| (folder.as_path(), index))
            .collect();
        let mut places = vec![Vec::new(); shown.len()];
        let mut unlisted = Vec::new();
        let mut ends: Option<[&PathBuf; 2]> = None;
        for path in results.iter() {
            let Some(&folder) = path.parent().and_then(|parent| folders.get(parent)) else {
                continue;
            };
            ends = Some([ends.map_or(path, |[first, _]| first), path]);
            match shown[folder].1.position(path) {
                Some(place) => places[folder].push(place),
                None => unlisted.push(path.clone()),
            }
        }
        let chosen = shown
            .iter()
            .zip(places)
            .filter(|(_, places)| !places.is_empty())
            .map(|((_, listing), places)| (listing.clone(), runs_of(places)))
            .collect();
        Self {
            ends: ends.map(|ends| ends.map(PathBuf::clone)),
            shown: shown
                .iter()
                .map(|(_, listing)| listing.revision())
                .collect(),
            chosen,
            unlisted,
            results,
        }
    }
}

/// 挨着的并成一段。
fn runs_of(mut places: Vec<usize>) -> Vec<Range<usize>> {
    places.sort_unstable();
    let mut runs: Vec<Range<usize>> = Vec::new();
    for place in places {
        match runs.last_mut() {
            Some(run) if run.end == place => run.end += 1,
            _ => runs.push(place..place + 1),
        }
    }
    runs
}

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
        if self.tab().directory_collection_phase.scan_in_flight() {
            return Task::none();
        }
        let shown = self
            .shown_listings()
            .map(|(folder, listing)| (folder.to_path_buf(), listing.clone()))
            .collect();
        Task::perform(
            async move { LocatedResults::find(results, shown) },
            |located| Message::ResultsLocated(Box::new(located)),
        )
    }

    pub(in crate::app) fn accept_located_results(
        &mut self,
        located: LocatedResults,
    ) -> Task<Message> {
        // 找的工夫用户自己选了别的，或者又要选另一批了。
        let still_awaited = matches!(
            &self.tab().awaited,
            Some(AwaitedEntries::Select(results)) if Arc::ptr_eq(results, &located.results)
        );
        if !still_awaited {
            release_in_background(located);
            return Task::none();
        }
        let shown = self.shown_listings().map(|(_, listing)| listing.revision());
        // 找的工夫列表又变了、重读起来了：照新的再找一遍。
        let outdated = !shown.eq(located.shown.iter().copied())
            || self.tab().directory_collection_phase.scan_in_flight();
        if outdated {
            return self.look_for_awaited_entries();
        }
        let LocatedResults {
            results,
            chosen,
            unlisted,
            ends,
            ..
        } = located;
        let tab = self.tab_mut();
        tab.awaited = None;
        if let Some([first, last]) = ends {
            tab.selected_paths.replace_with(&chosen);
            tab.selected_paths.extend(unlisted);
            tab.selection_anchor = Some(first);
            self.pending_keyboard_column_focus = None;
            self.focus_path(last);
        }
        release_in_background(results);
        Task::none()
    }

    /// 活动标签显示着的文件夹和它们的列表：当前文件夹，原地展开的、分栏里开着的。
    fn shown_listings(&self) -> impl Iterator<Item = (&Path, &DirectoryEntrySnapshot)> {
        let tab = self.tab();
        let current = tab.current_directory().map(|folder| (folder, &tab.entries));
        let opened = tab.expanded_directories.iter();
        let opened = opened.filter(|(_, folder)| folder.status.has_listing());
        current
            .into_iter()
            .chain(opened.map(|(path, folder)| (path.as_path(), &folder.entries)))
    }

    /// 文件操作移走了焦点所在的项：焦点落到同一串里它后面（没有就前面）第一个还在的项。
    pub(in crate::app) fn focus_after_removal(&mut self, removed: PathBatch) -> Task<Message> {
        let focused = self.tab().selected.clone();
        let Some(gone) = focused.filter(|focused| removed.covers(focused)) else {
            release_in_background(removed);
            return Task::none();
        };
        let [before, after] = self.shown_around(&gone);
        Task::perform(
            async move {
                let mut paths = after.entries().map(DirectoryEntry::path);
                let next = removed.first_outside(&mut paths).or_else(|| {
                    removed.first_outside(before.entries().rev().map(DirectoryEntry::path))
                });
                (gone, next.map(Path::to_path_buf))
            },
            |(gone, next)| Message::FocusedEntryRemoved { gone, next },
        )
    }

    pub(in crate::app) fn accept_focus_after_removal(
        &mut self,
        gone: PathBuf,
        next: Option<PathBuf>,
    ) -> Task<Message> {
        // 找的工夫用户自己点了别的。
        if self.tab().selected.as_ref() != Some(&gone) {
            return Task::none();
        }
        // 让给下一个不是用户自己选的：做出来的还在等的照样等。
        let awaited = self.tab_mut().awaited.take();
        let focusing = match next.filter(|next| self.entry_for_path(next).is_some()) {
            Some(next) => self.select_path_from_keyboard(next),
            None => {
                self.clear_file_selection();
                self.preview_engine.clear_preview();
                Task::none()
            }
        };
        self.tab_mut().awaited = awaited;
        focusing
    }

    /// 和 `path` 同一串的，它前面的和它后面的：分栏里是它那一栏，别的视图是整串。
    fn shown_around(&self, path: &Path) -> [OperationTargets; 2] {
        let mut around = [OperationTargets::default(), OperationTargets::default()];
        if self.tab().view_mode() == BrowserViewMode::Columns {
            let column = path
                .parent()
                .and_then(|folder| self.directory_listing(folder));
            if let Some((column, place)) =
                column.and_then(|column| Some((column, column.position(path)?)))
            {
                around[0].push(column, 0..place);
                around[1].push(column, place + 1..column.len());
            }
            return around;
        }
        let pane = self
            .pane_view(self.active_pane_id())
            .expect("活动窗格一直在");
        let rows = self.list_items(pane.id);
        let Some(place) = rows.selectable_position(pane, path) else {
            return around;
        };
        [0..place, place + 1..rows.selectable_len()].map(|items| match items.is_empty() {
            true => OperationTargets::default(),
            false => rows.item_targets(pane, &[items]),
        })
    }
}
