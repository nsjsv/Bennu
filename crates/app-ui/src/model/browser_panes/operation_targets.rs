use std::ops::Range;
use std::path::PathBuf;

use file_core::DirectoryEntry;

use super::DirectoryEntrySnapshot;

/// 动手做事时作用的那几个，按显示的先后：哪份快照里的哪几段。拿到它不用逐项看，全选十万个也是一下；
/// 要路径的带着它去后台取。
#[derive(Debug, Clone, Default)]
pub(crate) struct OperationTargets {
    listings: Vec<DirectoryEntrySnapshot>,
    /// 在 `listings` 的第几份里，从第几个到第几个。
    runs: Vec<(u32, Range<u32>)>,
}

impl OperationTargets {
    /// 接在最后面：`listing` 里的这一段。
    pub(crate) fn push(&mut self, listing: &DirectoryEntrySnapshot, indices: Range<usize>) {
        if indices.is_empty() {
            return;
        }
        if self
            .listings
            .last()
            .is_none_or(|last| last.revision() != listing.revision())
        {
            self.listings.push(listing.clone());
        }
        let listing = self.listings.len() as u32 - 1;
        let (start, end) = (indices.start as u32, indices.end as u32);
        match self.runs.last_mut() {
            Some((last, run)) if *last == listing && run.end == start => run.end = end,
            _ => self.runs.push((listing, start..end)),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.runs.iter().map(|(_, run)| run.len()).sum()
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = &DirectoryEntry> + '_ {
        self.runs.iter().flat_map(|(listing, run)| {
            &self.listings[*listing as usize][run.start as usize..run.end as usize]
        })
    }

    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::with_capacity(self.len());
        paths.extend(self.entries().map(|entry| entry.path().to_path_buf()));
        paths
    }
}
