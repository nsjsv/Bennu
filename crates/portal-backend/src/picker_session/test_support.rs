//! 测试用的行号 ↔ 路径换算：测试按“第几行”描述场景，会话按路径工作。

use std::path::PathBuf;

use super::{PickerSession, SessionMessage};

impl PickerSession {
    /// 第 index 行的路径；越界给一个不存在的路径（测试“点到已经没了的行”）。
    pub(crate) fn row_path(&self, index: usize) -> PathBuf {
        self.rows
            .get(index)
            .map(|row| row.entry.path().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/nonexistent-row"))
    }

    fn lane_path(&self, lane: usize, index: usize) -> PathBuf {
        self.column_entries_iter(lane)
            .nth(index)
            .map(|entry| entry.path().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/nonexistent-row"))
    }

    /// 列表点了第 index 行（按着 Ctrl、Shift 照列表自己认选中的规则）：交来的是列表认完的选中。
    pub(crate) fn entry_click(&self, index: usize, ctrl: bool, shift: bool) -> SessionMessage {
        let paths: Vec<PathBuf> = self
            .rows
            .iter()
            .map(|row| row.entry.path().to_path_buf())
            .collect();
        let (paths, cursor) = self.clicked(&paths, self.row_path(index), ctrl, shift);
        SessionMessage::EntriesChosen { paths, cursor }
    }

    /// 列表照修饰键认出的选中：Shift 从锚点到点的那一项，Ctrl 加上或去掉它，都不按只选它。
    fn clicked(
        &self,
        order: &[PathBuf],
        path: PathBuf,
        ctrl: bool,
        shift: bool,
    ) -> (Vec<PathBuf>, Option<PathBuf>) {
        let mut chosen = self.selected_paths();
        if shift {
            let anchor = self
                .selection
                .anchor()
                .and_then(|anchor| order.iter().position(|candidate| candidate == anchor))
                .unwrap_or(0);
            let Some(at) = order.iter().position(|candidate| *candidate == path) else {
                return (chosen, Some(path));
            };
            let (low, high) = (anchor.min(at), anchor.max(at));
            chosen = order[low..=high].to_vec();
        } else if ctrl {
            match chosen.iter().position(|candidate| *candidate == path) {
                Some(at) => {
                    chosen.remove(at);
                }
                None => chosen.push(path.clone()),
            }
        } else {
            chosen = vec![path.clone()];
        }
        (chosen, Some(path))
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

    pub(crate) fn column_click(
        &self,
        lane: usize,
        index: usize,
        ctrl: bool,
        shift: bool,
    ) -> SessionMessage {
        let order: Vec<PathBuf> = self
            .column_entries_iter(lane)
            .map(|entry| entry.path().to_path_buf())
            .collect();
        let (paths, cursor) = self.clicked(&order, self.lane_path(lane, index), ctrl, shift);
        SessionMessage::ColumnEntriesChosen {
            lane,
            paths,
            cursor,
        }
    }

    /// 光标在作用域里的位置（列表 = 行号；多栏 = 焦点栏里的位置）。
    pub(crate) fn list_cursor(&self) -> Option<usize> {
        let cursor = self.keyboard_nav.cursor()?;
        self.scope_entries()
            .iter()
            .position(|entry| entry.path() == cursor)
    }

    /// 空格预览目标所在行。
    pub(crate) fn primary_selected_row(&self) -> Option<usize> {
        let target = self.preview_target_entry()?.path().to_path_buf();
        self.rows.iter().position(|row| row.entry.path() == target)
    }

    /// 第 lane 栏的光标位置（光标只在焦点栏）。
    pub(crate) fn columns_cursor(&self, lane: usize) -> Option<usize> {
        if lane != self.columns.focused() {
            return None;
        }
        self.list_cursor()
    }

    pub(crate) fn column_entry(
        &self,
        lane: usize,
        index: usize,
    ) -> Option<&file_core::entry::DirectoryEntry> {
        self.column_entries_iter(lane).nth(index)
    }

    pub(crate) fn columns_row_highlighted(&self, lane: usize, index: usize) -> bool {
        self.column_entry(lane, index)
            .is_some_and(|entry| self.columns_entry_highlighted(lane, entry.path()))
    }

    pub(crate) fn row_highlighted(&self, index: usize) -> bool {
        self.rows
            .get(index)
            .is_some_and(|row| self.entry_highlighted(row.entry.path()))
    }

    /// 光标在文件夹行上时的行号。
    pub(crate) fn cursor_directory_row(&self) -> Option<usize> {
        let index = self.list_cursor()?;
        (self.rows.get(index)?.entry.followed_kind() == file_core::entry::FileKind::Directory)
            .then_some(index)
    }
}
