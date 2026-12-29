//! 测试用的：点第几行交来什么、第几行怎么样了。

use std::path::{Path, PathBuf};

use file_core::entry::{DirectoryEntry, FileKind};
use tondo_ui::{Selection, Settled};

use super::{PickerSession, SessionEffect, SessionMessage};

impl PickerSession {
    /// 第 index 行的路径；越界给一个不存在的路径（测试“点到已经没了的行”）。
    pub(crate) fn row_path(&self, index: usize) -> PathBuf {
        self.rows()
            .get(index)
            .map(|row| row.entry.path().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/nonexistent-row"))
    }

    /// 第 `row` 行点一下（按着 Ctrl、Shift 照列表控件的规则）交来的选中。
    fn clicked(&self, row: usize, ctrl: bool, shift: bool) -> Selection {
        if shift {
            let from = self.selection.anchor().unwrap_or(0);
            let reached = from.min(row)..from.max(row) + 1;
            return Selection::new(vec![reached], Some(from), Some(row));
        }
        if !ctrl {
            return Selection::only(row);
        }
        let only = row..row + 1;
        let chosen = match self.selection.contains(row) {
            true => self.selection.without(&[only]),
            false => {
                let ranges = self.selection.ranges().iter().cloned();
                Selection::new(ranges.chain([only]).collect(), None, None)
            }
        };
        chosen.focused_on(row)
    }

    pub(crate) fn entry_click(&self, row: usize, ctrl: bool, shift: bool) -> SessionMessage {
        SessionMessage::EntriesChosen(self.clicked(row, ctrl, shift))
    }

    pub(crate) fn entry_double_click(&self, index: usize) -> SessionMessage {
        SessionMessage::EntryDoubleClicked {
            path: self.row_path(index),
        }
    }

    pub(crate) fn expand_toggle(&self, index: usize) -> SessionMessage {
        SessionMessage::EntryExpandToggled {
            path: self.row_path(index),
        }
    }

    /// 在第 `lane` 栏的第 `index` 行点一下：按下时选中，没按 Ctrl、Shift 的松开时定下来。
    pub(crate) fn click_in_column(
        &mut self,
        lane: usize,
        index: usize,
        ctrl: bool,
        shift: bool,
    ) -> SessionEffect {
        let chosen = self.clicked(index, ctrl, shift);
        let marked = self.update(SessionMessage::ColumnEntriesChosen { lane, chosen });
        if ctrl || shift {
            return marked;
        }
        let how = Settled::Clicked;
        self.update(SessionMessage::ColumnChoiceSettled { lane, how })
    }

    /// 选中的行号。
    pub(crate) fn selection(&self) -> Vec<usize> {
        self.selection.iter().collect()
    }

    /// 光标在作用域里的位置（列表 = 行号；多栏 = 焦点栏里的位置）。
    pub(crate) fn list_cursor(&self) -> Option<usize> {
        self.selection.cursor()
    }

    pub(crate) fn cursor_path(&self) -> Option<&Path> {
        self.cursor_entry().map(DirectoryEntry::path)
    }

    /// 空格预览目标所在行。
    pub(crate) fn primary_selected_row(&self) -> Option<usize> {
        self.scope().position(self.preview_target_entry()?.path())
    }

    /// 第 lane 栏的光标位置（光标只在焦点栏）。
    pub(crate) fn columns_cursor(&self, lane: usize) -> Option<usize> {
        self.selection
            .cursor()
            .filter(|_| lane == self.columns.focused())
    }

    pub(crate) fn column_entry(&self, lane: usize, index: usize) -> Option<&DirectoryEntry> {
        self.lane_rows(lane).get(index).map(|row| &row.entry)
    }

    pub(crate) fn columns_row_highlighted(&self, lane: usize, index: usize) -> bool {
        lane == self.columns.focused() && self.lane_chosen(lane).contains(index)
    }

    pub(crate) fn row_highlighted(&self, index: usize) -> bool {
        self.selection.contains(index) || self.selection.cursor() == Some(index)
    }

    /// 光标在文件夹行上时的行号。
    pub(crate) fn cursor_directory_row(&self) -> Option<usize> {
        let row = self.selection.cursor()?;
        (self.scope().entry(row).followed_kind() == FileKind::Directory).then_some(row)
    }
}
