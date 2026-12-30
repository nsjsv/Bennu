//! 选中、Shift 的起点、键盘光标：三种视图共用一份 [`Selection`]，和列表控件用的是同一个，记的是作用域那一串
//! （[`EntryList`](super::entry_list::EntryList)）里的行号。
//!
//! 作用域：列表与大图是全部行，多栏是焦点栏；选中只在作用域里（多栏不跨栏）。

use std::path::{Path, PathBuf};

use file_core::entry::{DirectoryEntry, FileKind};
use tondo_ui::Selection;

use super::entry_list::EntryList;
use super::{PickerSession, PickerViewMode, SessionEffect};
use crate::picker_request::PickerKind;
use crate::picker_session::PickerLocation;

/// 键盘落在条目上时怎么改选中。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectionGesture {
    /// 只选它。
    Replace,
    /// Shift：从起点到它这一段。
    Extend,
}

impl PickerSession {
    /// 这个条目在当前模式下能不能成为答案。保存窗里所有条目都能点亮（文件取名、文件夹回车进入）。
    pub(crate) fn entry_selectable(&self, entry: &DirectoryEntry) -> bool {
        match &self.kind {
            PickerKind::OpenFile {
                directory: true, ..
            } => entry.followed_kind() == FileKind::Directory,
            PickerKind::OpenFile { .. } => {
                entry.followed_kind() != FileKind::Directory && !entry.is_broken_symlink()
            }
            PickerKind::SaveFile { .. } | PickerKind::SaveFiles { .. } => true,
        }
    }

    /// 变淡显示：选不了、也进不去的条目（选文件夹时的文件，坏链接）。文件夹总能进入，不变淡。
    pub(crate) fn entry_dimmed(&self, entry: &DirectoryEntry) -> bool {
        entry.followed_kind() != FileKind::Directory && !self.entry_selectable(entry)
    }

    /// 作用域是第几串。
    pub(super) fn scope_index(&self) -> usize {
        match self.view_mode() {
            PickerViewMode::Columns => self.columns.focused(),
            PickerViewMode::List | PickerViewMode::Icons => 0,
        }
    }

    pub(super) fn scope(&self) -> &EntryList {
        &self.lists[self.scope_index()]
    }

    /// 作用域里选中的，和光标。
    pub(crate) fn chosen(&self) -> &Selection {
        &self.selection
    }

    /// 列表、键盘认完的选中：只留选得了的（光标可以停在选不了的上面）；只能选一个时只留光标那一项；保存窗里落在文件上
    /// 就拿它的名字。
    pub(super) fn choose(&mut self, chosen: Selection) {
        let chosen = match (self.selects_many(), chosen.cursor()) {
            (true, _) => chosen,
            (false, Some(cursor)) => Selection::only(cursor),
            (false, None) => Selection::default(),
        };
        self.selection = chosen.without(&self.scope().unselectable);
        if !matches!(self.kind, PickerKind::SaveFile { .. }) {
            return;
        }
        let file = self
            .cursor_entry()
            .filter(|entry| entry.followed_kind() == FileKind::File)
            .map(|entry| entry.name().to_string_lossy().into_owned());
        if let Some(name) = file {
            self.name_input = name;
        }
    }

    /// 键盘落在第 `row` 行：选它，或者从起点连到它。
    pub(super) fn land_on_row(&mut self, row: usize, gesture: SelectionGesture) {
        let from = match gesture {
            SelectionGesture::Extend => self.selection.anchor().unwrap_or(row),
            SelectionGesture::Replace => row,
        };
        let reached = from.min(row)..from.max(row) + 1;
        self.choose(Selection::new(vec![reached], Some(from), Some(row)));
    }

    /// 键盘走进一栏，光标落到第一项。选文件时连它一起选上（亮着的就是回车交出去的）；选文件夹、保存时只放光标：走进来要的是
    /// 这个文件夹，不是它里面的第一项，打好的名字也不换掉。
    pub(super) fn put_cursor_on_first(&mut self) {
        match self.kind {
            PickerKind::OpenFile {
                directory: false, ..
            } => self.choose(Selection::only(0)),
            PickerKind::OpenFile {
                directory: true, ..
            }
            | PickerKind::SaveFile { .. }
            | PickerKind::SaveFiles { .. } => {
                self.selection = Selection::new(Vec::new(), None, Some(0));
            }
        }
    }

    /// 选着的、光标在的正是 `paths`（扔了、改了名字）：都放开。列表要等重读才知道它们不在了，这之间按回车不能把它们
    /// 交给别的程序，回车打开的是光标在的那个，所以光标也不留。
    pub(super) fn let_go_of(&mut self, paths: &[PathBuf]) {
        let cursor = self.cursor_entry().map(DirectoryEntry::path);
        if cursor.is_some_and(|cursor| paths.iter().any(|path| path == cursor))
            || self.selected_paths() == paths
        {
            self.selection = Selection::default();
        }
    }

    /// 光标所在的条目。
    pub(super) fn cursor_entry(&self) -> Option<&DirectoryEntry> {
        self.selection.cursor().map(|row| self.scope().entry(row))
    }

    /// 确认集：作用域里选中的条目，按显示顺序。
    pub(crate) fn selected_paths(&self) -> Vec<PathBuf> {
        self.scope().paths(&self.selection)
    }

    /// 空格预览的目标：最后落到的条目（光标），没有就取 Shift 的起点。
    pub(crate) fn preview_target_entry(&self) -> Option<&DirectoryEntry> {
        let row = self.selection.cursor().or(self.selection.anchor())?;
        Some(self.scope().entry(row))
    }

    /// 双击或回车一个条目：文件夹进去；文件在选文件窗里和按「打开」一样，交选中的。光标在的那个不一定选着：选中的被删了，光标
    /// 留在原位置、指着下一个，那不是用户选的。
    pub(super) fn activate_entry(&mut self, path: &Path) -> SessionEffect {
        let Some(row) = self.scope().position(path) else {
            return SessionEffect::None;
        };
        if self.scope().entry(row).followed_kind() == FileKind::Directory {
            return self.begin_navigation(PickerLocation::Directory(path.to_path_buf()));
        }
        self.activate_file(row)
    }

    /// 作用域第 `row` 行的文件的激活（列表、大图、多栏共用）。
    pub(super) fn activate_file(&mut self, row: usize) -> SessionEffect {
        match self.kind {
            PickerKind::OpenFile { .. } => {
                if !self.entry_selectable(self.scope().entry(row)) {
                    return SessionEffect::None;
                }
                self.confirm()
            }
            PickerKind::SaveFile { .. } => {
                self.name_input = self
                    .scope()
                    .entry(row)
                    .name()
                    .to_string_lossy()
                    .into_owned();
                SessionEffect::None
            }
            // 返回的是调用方给的名字列表，与单个条目无关。
            PickerKind::SaveFiles { .. } => SessionEffect::None,
        }
    }

    /// 能一次选好几个：调用方要了多选的打开窗口（Ctrl、Shift、Ctrl+A、框选都看它）。
    pub(super) fn selects_many(&self) -> bool {
        matches!(self.kind, PickerKind::OpenFile { multiple: true, .. })
    }

    /// Ctrl+A：多选的选文件窗里，作用域内能选的全选。
    pub(super) fn select_all(&mut self) {
        if self.selects_many() {
            self.choose(self.selection.all(self.scope().rows.len()));
        }
    }
}
