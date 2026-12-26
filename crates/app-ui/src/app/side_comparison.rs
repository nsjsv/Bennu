//! “选中两边不一样的”：分屏两侧各看着一个文件夹时，在后台比（`crate::folder_comparison`），每一侧选中只有它有的、比
//! 另一侧新的，底栏说各选了几个。不动文件：用户看过再复制到另一侧，两边就补齐了。

use crate::task::Task;

use super::FileBrowser;
use crate::folder_comparison::{compare_folders, FolderDifferences};
use crate::model::{BrowserPaneId, DirectoryEntrySnapshot, Message};

/// 分屏的一侧，和它看着的文件夹里列着的。
#[derive(Debug, Clone)]
pub(crate) struct ComparedSide {
    pane: BrowserPaneId,
    entries: DirectoryEntrySnapshot,
}

/// 比完了：正用着的那一侧和另一侧，各要选中哪几项。
#[derive(Debug, Clone)]
pub(crate) struct ComparedSides {
    here: ComparedSide,
    there: ComparedSide,
    differences: Result<FolderDifferences, String>,
}

impl FileBrowser {
    /// 分屏的两侧都看着读完了的文件夹时才能比。
    pub(super) fn comparable_sides(&self) -> Option<(ComparedSide, ComparedSide)> {
        let side = |pane| {
            let entries = self.pane_by_id(pane)?.tab().whole_shown_listing()?.clone();
            Some(ComparedSide { pane, entries })
        };
        Some((side(self.active_pane_id())?, side(self.other_pane_id()?)?))
    }

    pub(super) fn compare_sides(&mut self) -> Task<Message> {
        let Some((here, there)) = self.comparable_sides() else {
            return self.show_hint(tr!("Open a folder on each side of a split view first"));
        };
        Task::perform(
            async move {
                let compared = move || {
                    let differences = compare_folders(&here.entries, &there.entries);
                    ComparedSides {
                        here,
                        there,
                        differences,
                    }
                };
                let compared = tokio::task::spawn_blocking(compared).await;
                compared.expect("比较文件夹不会崩")
            },
            |compared| Message::SidesCompared(Box::new(compared)),
        )
    }

    /// 比的时候有一侧去了别的文件夹、关掉了，就不选。
    pub(super) fn accept_compared_sides(&mut self, compared: ComparedSides) -> Task<Message> {
        let ComparedSides {
            here,
            there,
            differences,
        } = compared;
        let differences = match differences {
            Ok(differences) => differences,
            Err(error) => {
                self.show_global_error(tr!("Could not compare the two sides: %1", error));
                return Task::none();
            }
        };
        let (Some(here_chosen), Some(there_chosen)) = (
            self.still_listed(&here, differences.first),
            self.still_listed(&there, differences.second),
        ) else {
            return Task::none();
        };
        let hint = match (here_chosen.1.len(), there_chosen.1.len()) {
            (0, 0) => tr!("Both sides are the same"),
            (here, there) => tr!(
                "Selected what is new or newer: %1 on this side, %2 on the other",
                here,
                there
            ),
        };
        let rename = self.commit_rename_if_active();
        for (side, (entries, chosen)) in [(here, here_chosen), (there, there_chosen)] {
            self.choose_in_pane(side.pane, &entries, chosen);
        }
        Task::batch([
            rename,
            self.show_hint(hint),
            self.schedule_selected_metadata_for_all_panes(),
        ])
    }

    /// `side` 现在列着的，和 `chosen` 在里面是第几项（比的时候没了的不算）；它不看着那个文件夹了就没有。
    fn still_listed(
        &self,
        side: &ComparedSide,
        chosen: Vec<usize>,
    ) -> Option<(DirectoryEntrySnapshot, Vec<usize>)> {
        let listed = self.pane_by_id(side.pane)?.tab().whole_shown_listing()?;
        if listed.directory() != side.entries.directory() {
            return None;
        }
        let chosen = match listed.revision() == side.entries.revision() {
            true => chosen,
            false => {
                let position = |at: usize| listed.position(side.entries[at].path());
                chosen.into_iter().filter_map(position).collect()
            }
        };
        Some((listed.clone(), chosen))
    }

    fn choose_in_pane(
        &mut self,
        pane: BrowserPaneId,
        entries: &DirectoryEntrySnapshot,
        chosen: Vec<usize>,
    ) {
        let first = chosen
            .first()
            .map(|first| entries[*first].path().to_path_buf());
        let tab = self
            .pane_by_id_mut(pane)
            .expect("刚按它列着的算过")
            .tab_mut();
        tab.selected_paths.clear();
        tab.selected_paths.select_indices(entries, chosen);
        tab.selection_anchor = first.clone();
        tab.selected = first.clone();
        if let (true, Some(first)) = (pane == self.active_pane_id(), first) {
            self.focus_path(first);
        }
    }
}

#[cfg(test)]
#[path = "side_comparison_tests.rs"]
mod tests;
