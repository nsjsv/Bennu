//! 右键菜单对着谁。右键不是点（2026-12-23 用户：「右键 不等于 点击」）：按在没选中的一项上时，列表里选中的照样
//! 亮着，那一项只围一圈边；点了菜单里的一项，它才真成了选中的；菜单什么都没点就收起，和没按过一样。
//!
//! 菜单里有什么、每一项做什么都看选中的：菜单开着时把选中借给它对着的那几项，原来选的记在这里，画的时候照记着的画。

use std::path::PathBuf;

use super::FileBrowser;
use crate::model::{BrowserPaneId, ListSelection, Message, SelectedPaths};
use crate::task::Task;

pub(super) struct ChoiceBeforeMenu {
    pane: BrowserPaneId,
    tab: usize,
    paths: SelectedPaths,
    focus: Option<PathBuf>,
    anchor: Option<PathBuf>,
    column: Option<PathBuf>,
    /// 借出去以后选中的版本：又变过（菜单开着时换了文件夹、选了别的）就不算借着了，见 [`FileBrowser::lent_choice`]。
    lent: u64,
}

/// 画成选中的那几个。
pub(super) struct ShownChoice<'a> {
    pub(super) paths: &'a SelectedPaths,
    pub(super) anchor: Option<&'a PathBuf>,
    pub(super) focus: Option<&'a PathBuf>,
}

impl FileBrowser {
    /// 右键按在这几项上（空的是空白处）；`column` 是分栏里的哪一栏。
    pub(super) fn point_menu_at(
        &mut self,
        pane_id: BrowserPaneId,
        column: Option<PathBuf>,
        chosen: ListSelection,
    ) -> Task<Message> {
        // 菜单开着又在别处按了右键：先还掉上一次借的。
        let restored = self.restore_choice_before_menu();
        let tab = self.pane_tab(pane_id);
        let mut before = ChoiceBeforeMenu {
            pane: pane_id,
            tab: tab.id,
            paths: tab.selected_paths.clone(),
            focus: tab.selected.clone(),
            anchor: tab.selection_anchor.clone(),
            column: self.focused_column_directory.clone(),
            lent: 0,
        };
        let pointed = match column {
            Some(directory) => self.mark_in_column(pane_id, directory, chosen),
            None => self.choose_list_selection(pane_id, chosen),
        };
        let now = &self.pane_tab(pane_id).selected_paths;
        // 按在选中的一个上：菜单对着的就是选中的，没有什么要还。
        if !now.same_items(&before.paths) {
            before.lent = now.revision();
            self.menu_target = Some(before);
        }
        Task::batch([restored, pointed])
    }

    /// 点了菜单里的一项：它对着的那几个从此就是选中的。
    pub(super) fn keep_menu_target(&mut self) {
        self.menu_target = None;
    }

    /// 菜单收起了：没点过要改选中的，还是原来选的那几个。
    pub(super) fn restore_choice_before_menu(&mut self) -> Task<Message> {
        let lent = self.lent_choice().is_some();
        let Some(before) = self.menu_target.take().filter(|_| lent) else {
            return Task::none();
        };
        self.activate_pane(before.pane);
        self.focused_column_directory = before.column;
        let tab = self.tab_mut();
        tab.selected_paths = before.paths;
        tab.selected = before.focus;
        tab.selection_anchor = before.anchor;
        Task::batch([
            self.schedule_selected_metadata_for_all_panes(),
            self.request_browser_session_save(),
        ])
    }

    /// 选中现在借给菜单对着的那几项时，原来选的。选中又变过就不算了：画成选中的和删除、复制动手的总是同一批。
    fn lent_choice(&self) -> Option<&ChoiceBeforeMenu> {
        let before = self.menu_target.as_ref()?;
        let tab = self.pane_by_id(before.pane)?.tab();
        (tab.id == before.tab && tab.selected_paths.revision() == before.lent).then_some(before)
    }

    pub(super) fn shown_choice(&self, pane_id: BrowserPaneId) -> ShownChoice<'_> {
        match self.lent_choice().filter(|menu| menu.pane == pane_id) {
            Some(before) => ShownChoice {
                paths: &before.paths,
                anchor: before.anchor.as_ref(),
                focus: before.focus.as_ref(),
            },
            None => {
                let tab = self.pane_tab(pane_id);
                ShownChoice {
                    paths: &tab.selected_paths,
                    anchor: tab.selection_anchor.as_ref(),
                    focus: tab.selected.as_ref(),
                }
            }
        }
    }

    /// 画成选中的那几个：框和名字的颜色都照它，菜单开着时不会一个说选中、一个说没选中。
    pub(crate) fn shown_selected_paths(&self, pane_id: BrowserPaneId) -> &SelectedPaths {
        self.shown_choice(pane_id).paths
    }

    pub(super) fn unselected_menu_target(&self, pane_id: BrowserPaneId) -> Option<&SelectedPaths> {
        self.lent_choice().filter(|menu| menu.pane == pane_id)?;
        Some(&self.pane_tab(pane_id).selected_paths)
    }
}

#[cfg(test)]
#[path = "menu_target_tests.rs"]
mod tests;
