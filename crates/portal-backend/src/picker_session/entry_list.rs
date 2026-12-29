//! 显示着的一串条目：列表、大图是一串，多栏每栏一串。
//!
//! 选中、光标、菜单对着谁都是这一串里的行号（列表控件的 [`Selection`] 原样存着）：画一次、按一下、滚一下都不用把条目
//! 看一遍，也不拷路径。行号只在行变了（重读、展开、过滤、排序）时才会对不上，那时在唯一重建它的地方
//! （[`PickerSession::refresh_rows`](super::PickerSession)）按路径搬过去（[`EntryList::followed`]）。

use std::collections::HashSet;
use std::ffi::OsStr;
use std::ops::Range;
use std::path::{Path, PathBuf};

use file_core::entry::DirectoryEntry;
use tondo_ui::Selection;

/// 一行：列表里展开着的子级缩进 `depth` 级，其余都是 0。
pub(crate) struct PickerRow {
    pub(crate) entry: DirectoryEntry,
    pub(crate) depth: usize,
    /// 这个目录原地展开着（内容可能还在读）。
    pub(crate) is_open: bool,
}

#[derive(Default)]
pub(super) struct EntryList {
    pub(super) rows: Vec<PickerRow>,
    /// 哪几段行选不了、是照片、要先转换：选中一变就要问，重建时备好。
    pub(super) unselectable: Vec<Range<usize>>,
    pub(super) photos: Vec<Range<usize>>,
    pub(super) converting: Vec<Range<usize>>,
    /// 多栏里右边开着的那个文件夹在第几行。
    pub(super) opened: Option<usize>,
}

impl EntryList {
    pub(super) fn entry(&self, row: usize) -> &DirectoryEntry {
        &self.rows[row].entry
    }

    pub(super) fn position(&self, path: &Path) -> Option<usize> {
        // 整串比：逐段比路径慢十倍。
        let path = path.as_os_str();
        self.rows
            .iter()
            .position(|row| row.entry.path().as_os_str() == path)
    }

    pub(super) fn paths(&self, chosen: &Selection) -> Vec<PathBuf> {
        chosen
            .iter()
            .map(|row| self.entry(row).path().to_path_buf())
            .collect()
    }

    /// 是 `is` 的那些行，挨着的并成一段。
    pub(super) fn runs(&self, is: impl Fn(&DirectoryEntry) -> bool) -> Vec<Range<usize>> {
        let mut runs: Vec<Range<usize>> = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            if !is(&row.entry) {
                continue;
            }
            match runs.last_mut() {
                Some(last) if last.end == index => last.end = index + 1,
                _ => runs.push(index..index + 1),
            }
        }
        runs
    }

    /// `paths` 里有的那些行。
    pub(super) fn runs_of(&self, paths: &HashSet<&OsStr>) -> Vec<Range<usize>> {
        match paths.is_empty() {
            true => Vec::new(),
            false => self.runs(|entry| paths.contains(entry.path().as_os_str())),
        }
    }

    /// 在 `stale`（这一串换之前的样子）里选中的，在这一串里是哪些。没了的去掉；光标那一项没了就留在原来的位置上。
    pub(super) fn followed(&self, stale: &EntryList, held: &Selection) -> Selection {
        let paths = held
            .iter()
            .map(|row| stale.entry(row).path().as_os_str())
            .collect();
        let moved = |row: usize| self.position(stale.entry(row).path());
        let last = self.rows.len().checked_sub(1);
        let cursor = held
            .cursor()
            .and_then(|row| moved(row).or(last.map(|last| row.min(last))));
        Selection::new(self.runs_of(&paths), held.anchor().and_then(moved), cursor)
    }
}

/// `chosen` 里头一个落在 `runs`（从小到大）里的。
pub(super) fn first_chosen_in(chosen: &Selection, runs: &[Range<usize>]) -> Option<usize> {
    chosen.ranges().iter().find_map(|range| {
        let after = runs.partition_point(|run| run.end <= range.start);
        let run = runs.get(after).filter(|run| run.start < range.end)?;
        Some(run.start.max(range.start))
    })
}
