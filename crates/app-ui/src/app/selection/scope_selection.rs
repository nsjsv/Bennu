//! 全选与反选：都作用在同一个“选择范围”上（回收站、图标展开树的当前目录、多栏的当前栏、
//! 列表的全部可见行）。

use std::path::{Path, PathBuf};

use crate::task::Task;

use super::super::FileBrowser;
use super::RangeSource;
use crate::model::{BrowserLocation, BrowserViewMode, DirectoryEntrySnapshot, Message};

impl FileBrowser {
    pub(in crate::app) fn select_all_in_file_selection_scope(&mut self) -> Task<Message> {
        if !self.file_browser_content_shortcuts_enabled() {
            return Task::none();
        }
        let scope = self.selection_scope().map(|scope| {
            let first = scope.path(0).map(Path::to_path_buf);
            (scope.index_batches(0..scope.len()), first)
        });
        self.select_scope(scope)
    }

    /// 在全选的同一个范围里取反：选中的变成没选中，没选中的变成选中。
    pub(in crate::app) fn invert_selection_in_file_selection_scope(&mut self) -> Task<Message> {
        if !self.file_browser_content_shortcuts_enabled() {
            return Task::none();
        }
        let selected = &self.tab().selected_paths;
        let scope = self.selection_scope().map(|scope| {
            let unselected = (0..scope.len())
                .filter(|position| {
                    scope
                        .entry(*position)
                        .is_some_and(|(entries, index)| !selected.contains_entry(entries, index))
                })
                .collect::<Vec<_>>();
            let first = unselected
                .first()
                .and_then(|position| scope.path(*position))
                .map(Path::to_path_buf);
            (scope.index_batches(unselected), first)
        });
        self.select_scope(scope)
    }

    /// 选中换成这几批（按条目下标），锚点和焦点在 `first`。
    fn select_scope(
        &mut self,
        scope: Option<(Vec<(DirectoryEntrySnapshot, Vec<usize>)>, Option<PathBuf>)>,
    ) -> Task<Message> {
        self.cancel_expansion_follow_plans();
        let (batches, first) = scope.unwrap_or_default();
        let tab = self.tab_mut();
        tab.selected_paths.clear();
        for (entries, indices) in batches {
            tab.selected_paths.select_indices(&entries, indices);
        }
        tab.selection_anchor = first.clone();
        if let Some(path) = first {
            self.focus_path(path);
        } else {
            self.tab_mut().selected = None;
            self.rename_input.clear();
        }
        self.preview_engine.clear_preview();
        self.context_menu = None;
        self.schedule_selected_metadata_for_all_panes()
    }

    /// 全选的范围：回收站和列表是整串可见项，图标是交互面板（展开树里当前那个目录），多栏是
    /// 当前那一栏。
    fn selection_scope(&self) -> Option<RangeSource<'_>> {
        let tab = self.tab();
        let directory = match tab.view_mode() {
            _ if tab.location == BrowserLocation::Trash => {
                return self.item_sequence().map(RangeSource::Sequence)
            }
            BrowserViewMode::List => return self.item_sequence().map(RangeSource::Sequence),
            BrowserViewMode::Icons => self
                .icon_grid_expansion
                .as_ref()
                .map(|state| state.selection_directory().to_path_buf())
                .or(tab.current_directory().map(Path::to_path_buf)),
            BrowserViewMode::Columns => self.column_select_all_directory(),
        };
        self.directory_listing(&directory?)
            .map(RangeSource::Listing)
    }
}
