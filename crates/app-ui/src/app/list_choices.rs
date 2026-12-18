//! Tondo 画的列表自己认手势（点、Ctrl 点、Shift 点、框选、方向键），认完把选中的结果交过来；这里照结果
//! 改状态机里的选中。iced 版按指针事件自己认（`selection.rs`），主窗口搬完后那条路删掉。

use std::path::{Path, PathBuf};

use iced::Point;

use super::FileBrowser;
use crate::context_menu_rows::{file_context_menu_rows, MenuRow};
use crate::model::{BrowserLocation, BrowserPaneId, ListSelection, Message};
use crate::task::Task;

impl FileBrowser {
    /// 现在的窗格选中了它条目里的哪些，按列表认的样子给。
    pub(crate) fn list_selection(&self) -> ListSelection {
        let tab = self.tab();
        let position = |path: Option<&PathBuf>| path.and_then(|path| tab.entries.position(path));
        ListSelection {
            ranges: tab.selected_paths.ranges_in(&tab.entries),
            anchor: position(tab.selection_anchor.as_ref()),
            cursor: position(tab.selected.as_ref()),
        }
    }

    /// 在列表上按右键时的菜单。列表已经先把点到的选上了（点在空白处是清空），选中的就是菜单对着的。
    pub(crate) fn list_menu_rows(&self) -> Vec<MenuRow> {
        let tab = self.tab();
        let target = tab
            .selected
            .clone()
            .or_else(|| tab.selected_paths.iter().next().map(Path::to_path_buf));
        let menu = match (&tab.location, target, tab.current_directory()) {
            // 回收站的菜单是另一套，接到回收站那一块时再画。
            (BrowserLocation::Trash, _, _) => return Vec::new(),
            (_, Some(target), _) => self.entry_menu_state(target, Point::ORIGIN),
            (_, None, Some(directory)) => {
                self.blank_menu_state(directory.to_path_buf(), Point::ORIGIN)
            }
            // 搜索结果、网络位置没有「这个文件夹」的菜单。
            (_, None, None) => return Vec::new(),
        };
        file_context_menu_rows(
            &menu,
            &self.user_config.context_menus,
            self.keyboard_modifiers,
            self.user_config.file_grouping,
        )
    }

    /// 下标是这个窗格现在的条目里的：框架处理输入前先按最新的状态重新描述，列表看到的就是现在的条目。
    pub(super) fn choose_list_selection(
        &mut self,
        pane_id: BrowserPaneId,
        chosen: ListSelection,
    ) -> Task<Message> {
        self.activate_pane(pane_id);
        let rename = self.commit_rename_if_active();
        self.cancel_expansion_follow_plans();
        let tab = self.tab_mut();
        let entries = tab.entries.clone();
        let path = |index: usize| entries[index].path().to_path_buf();
        tab.selected_paths.clear();
        tab.selected_paths
            .select_indices(&entries, chosen.ranges.into_iter().flatten());
        tab.selection_anchor = chosen.anchor.map(path);
        match chosen.cursor.map(path) {
            Some(cursor) => self.focus_path(cursor),
            None => self.tab_mut().selected = None,
        }
        rename
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;
    use std::path::PathBuf;

    use file_core::{DirectoryEntry, EntryMetadata, FileKind};

    use crate::app::FileBrowser;
    use crate::config::default_user_config;
    use crate::model::{BrowserLocation, BrowserPaneId, ListSelection, Message};

    /// 列表认完交回来的选中，下次描述时原样读得回来：选中的几段、连选起点、焦点都对得上。
    #[test]
    fn a_chosen_list_selection_reads_back_unchanged() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.tab_mut().entries = (0..300)
            .map(|index| {
                DirectoryEntry::new(
                    PathBuf::from(format!("/workspace/item-{index:03}")),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                )
            })
            .collect();
        let chosen = ListSelection {
            ranges: vec![200..260, 5..70, 280..281],
            anchor: Some(5),
            cursor: Some(280),
        };

        drop(browser.update(Message::ListSelectionChosen(BrowserPaneId::PRIMARY, chosen)));

        let read = browser.list_selection();
        let mut ranges = read.ranges;
        ranges.sort_unstable_by_key(|range| range.start);
        let merged = ranges
            .iter()
            .fold(Vec::new(), |mut merged: Vec<Range<usize>>, range| {
                match merged.last_mut() {
                    Some(last) if last.end == range.start => last.end = range.end,
                    _ => merged.push(range.clone()),
                }
                merged
            });
        assert_eq!(merged, vec![5..70, 200..260, 280..281]);
        assert_eq!((read.anchor, read.cursor), (Some(5), Some(280)));
        assert_eq!(browser.tab().selected_paths.len(), 65 + 60 + 1);
        assert_eq!(
            browser.tab().selected.as_deref(),
            Some(std::path::Path::new("/workspace/item-280"))
        );
    }

    /// 右键菜单对着列表选中的：选中一个时改名改的是它；点在空白处（列表清空了选中）是文件夹本身的菜单。
    #[test]
    fn the_list_menu_targets_what_the_list_selected() {
        let (mut browser, _) = FileBrowser::new(default_user_config());
        browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
        browser.tab_mut().entries = (0..10)
            .map(|index| {
                DirectoryEntry::new(
                    PathBuf::from(format!("/workspace/item-{index}")),
                    FileKind::File,
                    EntryMetadata::default(),
                    false,
                )
            })
            .collect();
        let renames = |browser: &FileBrowser| -> Vec<PathBuf> {
            let mut rows = browser.list_menu_rows();
            let mut found = Vec::new();
            while let Some(row) = rows.pop() {
                rows.extend(row.members().iter().cloned());
                if let Message::BeginRename(path) = row.press_message() {
                    found.push(path);
                }
            }
            found
        };
        let choose = |browser: &mut FileBrowser, ranges: Vec<Range<usize>>, cursor| {
            let chosen = ListSelection {
                ranges,
                anchor: cursor,
                cursor,
            };
            drop(browser.update(Message::ListSelectionChosen(BrowserPaneId::PRIMARY, chosen)));
        };

        choose(&mut browser, vec![7..8], Some(7));
        assert_eq!(renames(&browser), vec![PathBuf::from("/workspace/item-7")]);

        choose(&mut browser, Vec::new(), None);
        assert!(!browser.list_menu_rows().is_empty());
        assert!(renames(&browser)
            .iter()
            .all(|path| !path.starts_with("/workspace/item-")));
    }
}
