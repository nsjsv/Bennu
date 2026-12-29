use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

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
    /// `listing` 里的全部。
    #[cfg(test)]
    pub(crate) fn all_of(listing: &DirectoryEntrySnapshot) -> Self {
        let mut targets = Self::default();
        targets.push(listing, 0..listing.len());
        targets
    }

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

    pub(crate) fn entries(&self) -> impl DoubleEndedIterator<Item = &DirectoryEntry> + '_ {
        self.runs.iter().flat_map(|(listing, run)| {
            &self.listings[*listing as usize][run.start as usize..run.end as usize]
        })
    }

    /// 按显示的先后第 `index` 个。
    pub(crate) fn get(&self, mut index: usize) -> Option<&DirectoryEntry> {
        for (listing, run) in &self.runs {
            if index < run.len() {
                return Some(&self.listings[*listing as usize][run.start as usize + index]);
            }
            index -= run.len();
        }
        None
    }

    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::with_capacity(self.len());
        paths.extend(self.entries().map(|entry| entry.path().to_path_buf()));
        paths
    }
}

/// 装着它的文件夹也在里面的去掉：文件夹整个搬走、删掉、压缩时，里面的已经跟着了，再单独做一遍不是找不到就是多一份。
/// 展开着的文件夹连同里面的一起选中、搜索结果里文件夹和里面的都中了，就会这样。
pub(crate) fn outermost_paths(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut folders: Vec<&Path> = paths.iter().filter_map(|path| path.parent()).collect();
    folders.dedup_by_key(|folder| folder.as_os_str());
    // 都在同一个文件夹里的，谁也不装着谁。
    if folders.len() < 2 {
        return paths;
    }
    let around: HashSet<&Path> = folders
        .iter()
        .flat_map(|folder| folder.ancestors())
        .collect();
    let chosen: HashSet<PathBuf> = paths
        .iter()
        .filter(|path| around.contains(path.as_path()))
        .cloned()
        .collect();
    paths.retain(|path| {
        !path
            .ancestors()
            .skip(1)
            .any(|around| chosen.contains(around))
    });
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_inside_a_chosen_folder_goes_with_it() {
        let outermost = |paths: &[&str]| {
            let paths = paths.iter().map(PathBuf::from).collect();
            outermost_paths(paths)
                .iter()
                .map(|path| path.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };

        assert_eq!(
            outermost(&["/a/x", "/a/x/1", "/a/x/y/2", "/a/xy", "/b/z/3"]),
            ["/a/x", "/a/xy", "/b/z/3"]
        );
        // 搜索结果里谁先谁后不一定。
        assert_eq!(outermost(&["/a/x/1", "/a/x"]), ["/a/x"]);
        assert_eq!(outermost(&["/a/1", "/a/2"]), ["/a/1", "/a/2"]);
    }
}
