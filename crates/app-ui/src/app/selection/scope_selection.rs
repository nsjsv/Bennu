//! 全选与反选：都作用在同一个“选择范围”上（回收站、图标展开树的当前目录、多栏的当前栏、
//! 列表的全部可见行）。

use crate::task::Task;

use super::super::FileBrowser;
use super::RangeSource;
use crate::model::{BrowserViewMode, DirectoryEntrySnapshot, Message};

impl FileBrowser {
    pub(in crate::app) fn select_all_in_file_selection_scope(&mut self) -> Task<Message> {
        if !self.file_browser_content_shortcuts_enabled() {
            return Task::none();
        }
        let scope = self.selection_scope();
        self.select_batches(scope.map(|scope| scope.index_batches(0..scope.len())))
    }

    /// 在全选的同一个范围里取反：选中的变成没选中，没选中的变成选中。
    pub(in crate::app) fn invert_selection_in_file_selection_scope(&mut self) -> Task<Message> {
        if !self.file_browser_content_shortcuts_enabled() {
            return Task::none();
        }
        let selected = &self.tab().selected_paths;
        let unselected = self.selection_scope().map(|scope| {
            scope.index_batches((0..scope.len()).filter(|position| {
                scope
                    .entry(*position)
                    .is_some_and(|(entries, index)| !selected.contains_entry(entries, index))
            }))
        });
        self.select_batches(unselected)
    }

    /// 选中换成这几批。焦点、连选起点还在里面的留在原处，不在了就没有，和拉框一样：把焦点挪到头一个，列表会滚回
    /// 最上面去露出它。
    fn select_batches(
        &mut self,
        batches: Option<Vec<(DirectoryEntrySnapshot, Vec<usize>)>>,
    ) -> Task<Message> {
        if self.tab().view_mode() == BrowserViewMode::Columns {
            // 没有焦点时，接着按的方向键也还在选的这一栏里走。
            self.focused_column_directory = self.column_select_all_directory();
        }
        let tab = self.tab_mut();
        tab.selected_paths.clear();
        for (entries, indices) in batches.unwrap_or_default() {
            tab.selected_paths.select_indices(&entries, indices);
        }
        let chosen = &tab.selected_paths;
        tab.selection_anchor.take_if(|anchor| !chosen.contains(anchor));
        if tab.selected.as_ref().is_some_and(|focus| !chosen.contains(focus)) {
            tab.focus_on(None);
        }
        self.schedule_selected_metadata_for_all_panes()
    }

    /// 全选的范围：多栏是当前那一栏，别的是整串可见项。
    fn selection_scope(&self) -> Option<RangeSource<'_>> {
        if self.tab().view_mode() == BrowserViewMode::Columns {
            return self
                .directory_listing(&self.column_select_all_directory()?)
                .map(RangeSource::Listing);
        }
        self.item_sequence().map(RangeSource::Sequence)
    }
}
