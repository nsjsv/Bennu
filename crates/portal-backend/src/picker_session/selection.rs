//! 选中、键盘光标与悬停：三种视图共用一份，全部按路径记。行号随展开、收起、重扫、过滤、排序
//! 变化，路径不变——按行号记会让选中落到别的条目上，确认时返回错的文件。
//!
//! 作用域：列表与大图是全部行，多栏是焦点栏；选中集只在作用域里（多栏不跨栏）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use file_core::entry::{DirectoryEntry, FileKind};

use super::{PickerSession, PickerViewMode, SessionEffect};
use crate::picker_request::PickerKind;
use crate::picker_session::PickerLocation;

/// 点击或键盘落在条目上时怎么改选中集（修饰键由 main 合成，视图只报裸点击）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectionGesture {
    /// 只选它。
    Replace,
    /// Ctrl：加上或去掉它。
    Toggle,
    /// Shift：从锚点到它这一段。
    Extend,
}

/// 选中集与 Shift 锚点。
#[derive(Debug, Default)]
pub(crate) struct EntrySelection {
    paths: HashSet<PathBuf>,
    anchor: Option<PathBuf>,
}

impl EntrySelection {
    pub(crate) fn contains(&self, path: &Path) -> bool {
        self.paths.contains(path)
    }

    pub(crate) fn anchor(&self) -> Option<&Path> {
        self.anchor.as_deref()
    }

    /// 选中集总在作用域里（`retain_scope_state` 维护），所以空不空就是“有没有选中可确认的”。
    pub(crate) fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.paths.clear();
        self.anchor = None;
    }

    pub(super) fn paths(&self) -> &HashSet<PathBuf> {
        &self.paths
    }

    /// 整个换掉（框选）。
    pub(super) fn set(&mut self, paths: HashSet<PathBuf>, anchor: Option<PathBuf>) {
        self.paths = paths;
        self.anchor = anchor;
    }

    fn replace(&mut self, path: &Path) {
        self.paths.clear();
        self.paths.insert(path.to_path_buf());
        self.anchor = Some(path.to_path_buf());
    }

    /// 只留 `present` 里还有的（被收起、过滤掉、换了栏的不再算选中）。
    fn retain_present(&mut self, present: &HashSet<PathBuf>) {
        self.paths.retain(|path| present.contains(path));
        if self
            .anchor
            .as_deref()
            .is_some_and(|anchor| !present.contains(anchor))
        {
            self.anchor = None;
        }
    }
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

    /// 作用域里的条目，按显示顺序：列表与大图是全部行，多栏是焦点栏。
    pub(super) fn scope_entries(&self) -> Vec<&DirectoryEntry> {
        match self.view_mode() {
            PickerViewMode::Columns => self.column_entries_iter(self.columns.focused()).collect(),
            PickerViewMode::List | PickerViewMode::Icons => {
                self.rows.iter().map(|row| &row.entry).collect()
            }
        }
    }

    /// 指针或键盘落在作用域里的条目上：光标先落（不可选的行也要看得见位置），再按手势改选中集。
    /// 保存窗点文件 = 取它的名字。
    pub(super) fn land_on_entry(&mut self, path: &Path, gesture: SelectionGesture) {
        let scope = self.scope_entries();
        let Some(entry) = scope.iter().find(|entry| entry.path() == path) else {
            return;
        };
        let entry = (*entry).clone();
        let order: Vec<PathBuf> = match gesture {
            SelectionGesture::Extend => scope
                .iter()
                .filter(|candidate| self.entry_selectable(candidate))
                .map(|candidate| candidate.path().to_path_buf())
                .collect(),
            SelectionGesture::Replace | SelectionGesture::Toggle => Vec::new(),
        };
        self.keyboard_nav.place_cursor(path);
        if matches!(self.kind, PickerKind::SaveFile { .. })
            && entry.followed_kind() == FileKind::File
        {
            self.name_input = entry.name().to_string_lossy().into_owned();
            self.overwrite_targets.clear();
        }
        if !self.entry_selectable(&entry) {
            // 落在不可选的行上：旧选中熄灭，否则“文件选中 + 文件夹光标”两处高亮。
            self.selection.clear();
            return;
        }
        match (gesture, self.selects_many()) {
            (SelectionGesture::Toggle, true) => {
                if !self.selection.paths.remove(path) {
                    self.selection.paths.insert(path.to_path_buf());
                }
                self.selection.anchor = Some(path.to_path_buf());
            }
            (SelectionGesture::Extend, true) => {
                let anchor = self.selection.anchor.clone();
                let span = anchor.as_deref().and_then(|anchor| {
                    let from = order.iter().position(|candidate| candidate == anchor)?;
                    let to = order.iter().position(|candidate| candidate == path)?;
                    Some(from.min(to)..=from.max(to))
                });
                match span {
                    Some(span) => self.selection.paths = order[span].iter().cloned().collect(),
                    None => self.selection.replace(path),
                }
            }
            _ => self.selection.replace(path),
        }
    }

    /// 列表自己认完的选中：和点一样，只留选得了的；只能选一个时只留刚点的那一项；保存窗里点的是文件就拿它的名字。
    pub(super) fn choose_entries(&mut self, paths: Vec<PathBuf>, cursor: Option<PathBuf>) {
        let scope = self.scope_entries();
        let selectable: HashSet<PathBuf> = scope
            .iter()
            .filter(|entry| self.entry_selectable(entry))
            .map(|entry| entry.path().to_path_buf())
            .collect();
        let pointed = cursor
            .as_deref()
            .and_then(|cursor| scope.iter().find(|entry| entry.path() == cursor))
            .map(|entry| (*entry).clone());
        match &pointed {
            Some(entry) => self.keyboard_nav.place_cursor(entry.path()),
            // 列表说没有光标（点了空白、右键空白）：旧的光标不留着，不然右键空白会出那一项的菜单。
            None => self.keyboard_nav.clear_cursor(),
        }
        if let Some(entry) = &pointed {
            if matches!(self.kind, PickerKind::SaveFile { .. })
                && entry.followed_kind() == FileKind::File
            {
                self.name_input = entry.name().to_string_lossy().into_owned();
                self.overwrite_targets.clear();
            }
        }
        let chosen: HashSet<PathBuf> = match self.selects_many() {
            true => paths
                .into_iter()
                .filter(|path| selectable.contains(path))
                .collect(),
            false => cursor
                .into_iter()
                .filter(|path| selectable.contains(path))
                .collect(),
        };
        let anchor = pointed
            .map(|entry| entry.path().to_path_buf())
            .filter(|path| chosen.contains(path));
        self.selection.set(chosen, anchor);
    }

    /// 行集或焦点栏变了以后：选中、光标只留作用域里还在的。
    pub(super) fn retain_scope_state(&mut self) {
        let present: HashSet<PathBuf> = self
            .scope_entries()
            .into_iter()
            .map(|entry| entry.path().to_path_buf())
            .collect();
        self.selection.retain_present(&present);
        if self
            .keyboard_nav
            .cursor()
            .is_some_and(|cursor| !present.contains(cursor))
        {
            self.keyboard_nav.clear_cursor();
        }
    }

    /// 高亮 = 选中集 ∪ 键盘光标。光标在不可选的行上时靠它保持可见。
    pub(crate) fn entry_highlighted(&self, path: &Path) -> bool {
        self.selection.contains(path) || self.keyboard_nav.cursor() == Some(path)
    }

    /// 选中了它（不算键盘光标）。
    pub(crate) fn entry_selected(&self, path: &Path) -> bool {
        self.selection.contains(path)
    }

    /// 键盘光标在哪一项上。
    pub(crate) fn cursor_path(&self) -> Option<&Path> {
        self.keyboard_nav.cursor()
    }

    pub(crate) fn entry_hovered(&self, path: &Path) -> bool {
        self.hovered.as_deref() == Some(path)
    }

    /// 确认集：作用域里选中的条目，按显示顺序。
    pub(crate) fn selected_paths(&self) -> Vec<PathBuf> {
        self.scope_entries()
            .into_iter()
            .filter(|entry| self.selection.contains(entry.path()))
            .map(|entry| entry.path().to_path_buf())
            .collect()
    }

    /// 空格预览的目标：最后落到的条目（光标），没有就取锚点。
    pub(crate) fn preview_target_entry(&self) -> Option<&DirectoryEntry> {
        let target = self
            .keyboard_nav
            .cursor()
            .or_else(|| self.selection.anchor())?;
        self.scope_entries()
            .into_iter()
            .find(|entry| entry.path() == target)
    }

    /// 双击或回车一个条目：文件夹进去；文件在选文件窗里确认（多选时确认当前选中集，里面一定有它）。
    pub(super) fn activate_entry(&mut self, path: &Path) -> SessionEffect {
        let Some(entry) = self
            .scope_entries()
            .into_iter()
            .find(|entry| entry.path() == path)
            .cloned()
        else {
            return SessionEffect::None;
        };
        if entry.followed_kind() == FileKind::Directory {
            return self.begin_navigation(PickerLocation::Directory(path.to_path_buf()));
        }
        self.activate_file(&entry)
    }

    /// 文件的激活（列表、大图、多栏共用）。
    pub(super) fn activate_file(&mut self, entry: &DirectoryEntry) -> SessionEffect {
        match self.kind {
            PickerKind::OpenFile { multiple, .. } => {
                if !self.entry_selectable(entry) {
                    return SessionEffect::None;
                }
                if !multiple || !self.selection.contains(entry.path()) {
                    self.selection.replace(entry.path());
                }
                self.confirm()
            }
            PickerKind::SaveFile { .. } => {
                self.name_input = entry.name().to_string_lossy().into_owned();
                self.overwrite_targets.clear();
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
        if !self.selects_many() {
            return;
        }
        let selectable: Vec<PathBuf> = self
            .scope_entries()
            .into_iter()
            .filter(|entry| self.entry_selectable(entry))
            .map(|entry| entry.path().to_path_buf())
            .collect();
        self.selection.anchor = selectable.first().cloned();
        self.selection.paths = selectable.into_iter().collect();
    }

    pub(super) fn set_hovered(&mut self, path: PathBuf) {
        self.hovered = Some(path);
    }

    /// 离开一行：只在悬停的还是它时清掉（进入下一行可能先于离开上一行到达）。
    pub(super) fn clear_hovered(&mut self, path: &Path) {
        if self.hovered.as_deref() == Some(path) {
            self.hovered = None;
        }
    }
}
