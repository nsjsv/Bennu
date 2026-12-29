//! 分屏的键盘命令：开 / 合分屏、切到另一侧、把选中项复制或移动到另一侧。

use std::path::PathBuf;

use crate::task::Task;

use super::FileBrowser;
use crate::model::{
    BrowserLocation, BrowserPane, BrowserPaneId, BrowserPaneLayout, BrowserTab, LandingFolder,
    Message, PendingOperation, SplitAxis, TransferSources,
};

impl FileBrowser {
    /// F3：只有一个窗格时，在右边再开一个窗格显示当前文件夹；已经分屏时，把另一侧的标签页
    /// 全部并回当前这一侧（一个都不丢），当前标签页不变。有一侧还是分开时的样子就直接收掉它：并过来只会多一个
    /// 一样的标签。
    pub(super) fn toggle_split_view(&mut self) -> Task<Message> {
        let Some(other) = self.other_pane_id() else {
            let directory = self
                .tab()
                .current_directory()
                .map(PathBuf::from)
                .unwrap_or_else(file_core::app_dirs::home_dir);
            return self.open_directory_in_split(directory, SplitAxis::Horizontal);
        };
        self.cancel_address_editing();
        let active = self.active_pane_id();
        if self.is_untouched_copy(other, active) {
            self.remove_pane(other, active);
        } else if self.is_untouched_copy(active, other) {
            self.remove_pane(active, other);
            self.follow_terminal_panel_directory();
        } else {
            self.merge_into_active_pane(other);
        }
        self.reset_active_pane_context();
        self.request_browser_session_save()
    }

    /// 窗格 `copy` 里只有一个标签，是对着 `original` 看着的地方后开的，没去过别处、没往里开栏、没选着什么。
    fn is_untouched_copy(&self, copy: BrowserPaneId, original: BrowserPaneId) -> bool {
        let shown = |id| self.pane_by_id(id).expect("分着屏，两侧都在");
        let (copy, original) = (shown(copy), shown(original).tab());
        let tab = copy.tab();
        copy.tabs.len() == 1
            && tab.id > original.id
            && tab.location.key() == original.location.key()
            && tab.back_stack.is_empty()
            && tab.forward_stack.is_empty()
            && tab.deepest_open_column_directory.is_none()
            && tab.selected_paths.is_empty()
    }

    /// 把另一个窗格 `other` 的标签页接到活动窗格后面，回到单窗格，活动窗格的当前标签页不变。
    pub(super) fn merge_into_active_pane(&mut self, other: BrowserPaneId) {
        let merged = self.remove_pane(other, self.active_pane_id());
        self.pane_mut().tabs.extend(merged.tabs);
    }

    /// 收掉窗格 `closing`，`remaining` 占满。读取按窗格认，它发起的没有别的窗格能接：都停下；读好了还在路上的
    /// 收信时认出来丢掉（[`Self::directory_load_is_current`]）。
    pub(super) fn remove_pane(
        &mut self,
        closing: BrowserPaneId,
        remaining: BrowserPaneId,
    ) -> BrowserPane {
        let index = self
            .panes
            .iter()
            .position(|pane| pane.id == closing)
            .expect("a split layout names panes that exist");
        let mut closed = self.panes.remove(index);
        closed.stop_reading();
        self.clear_directory_metadata_demands_for_pane(closing);
        self.pane_layout = BrowserPaneLayout::Single { active: remaining };
        closed
    }

    /// Ctrl+F3：键盘焦点换到另一侧的窗格。
    pub(super) fn focus_other_pane(&mut self) -> Task<Message> {
        if let Some(other) = self.other_pane_id() {
            self.activate_pane(other);
        }
        Task::none()
    }

    /// Shift+F5 / Shift+F6：选中项复制 / 移动到另一侧当前显示的文件夹，和粘贴走同一个落地入口
    /// （冲突询问、包内只读都一样），但不碰剪切状态。没分屏或另一侧不是文件夹时不做事。
    pub(super) fn transfer_selection_to_other_pane(
        &mut self,
        operation: fn(TransferSources) -> PendingOperation,
    ) -> Task<Message> {
        let Some(destination) = self.other_pane_landing() else {
            return Task::none();
        };
        let chosen = self.operation_targets();
        if chosen.is_empty() {
            return Task::none();
        }
        let sources = TransferSources {
            paths: chosen.into(),
            access: self.tab_access(),
        };
        self.land_operation_in(destination, operation(sources))
            .unwrap_or_else(Task::none)
    }

    /// 另一侧窗格显示着的、能往里放东西的文件夹；没分屏或另一侧不是文件夹时为 `None`。
    pub(super) fn other_pane_landing(&self) -> Option<LandingFolder> {
        self.other_pane_id()
            .and_then(|other| self.pane_by_id(other))
            .and_then(|pane| landing_folder_of(pane.tab()))
    }

    pub(crate) fn other_pane_id(&self) -> Option<BrowserPaneId> {
        match self.pane_layout {
            BrowserPaneLayout::Single { .. } => None,
            BrowserPaneLayout::Split {
                first,
                second,
                active,
                ..
            } => Some(if active == first { second } else { first }),
        }
    }
}

/// 另一侧能往里放东西的文件夹：地址栏写着的那个，或以管理员身份看着的（以管理员身份往里写）。
fn landing_folder_of(tab: &BrowserTab) -> Option<LandingFolder> {
    match &tab.location {
        BrowserLocation::Directory(directory) => Some(LandingFolder::own(
            tab.shown_directory_from(directory).to_path_buf(),
        )),
        BrowserLocation::Administrator(directory) => Some(LandingFolder {
            directory: directory.clone(),
            access: desktop_linux::FileAccess::Administrator,
        }),
        BrowserLocation::Trash | BrowserLocation::Search(_) | BrowserLocation::Network(_) => None,
    }
}

#[cfg(test)]
#[path = "split_commands_tests.rs"]
mod tests;
