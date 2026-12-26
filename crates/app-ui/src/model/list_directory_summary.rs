use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{folder_and_name, PathBatch};
pub(crate) use crate::directory_summary::RecursiveTotalSize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListDirectorySizeDisplayMode {
    ItemCount,
    RecursiveTotalSize,
}

impl Default for ListDirectorySizeDisplayMode {
    fn default() -> Self {
        Self::ItemCount
    }
}

impl ListDirectorySizeDisplayMode {
    pub(crate) fn config_value(self) -> &'static str {
        match self {
            Self::ItemCount => "item_count",
            Self::RecursiveTotalSize => "recursive_total_size",
        }
    }

    pub(crate) fn from_config_value(value: &str) -> Option<Self> {
        match value {
            "item_count" => Some(Self::ItemCount),
            "recursive_total_size" => Some(Self::RecursiveTotalSize),
            _ => None,
        }
    }

    pub(crate) fn uses_recursive_total_size(self) -> bool {
        matches!(self, Self::RecursiveTotalSize)
    }

    pub(crate) fn toggled(self) -> Self {
        match self {
            Self::ItemCount => Self::RecursiveTotalSize,
            Self::RecursiveTotalSize => Self::ItemCount,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListDirectorySummary {
    pub(crate) direct_child_count: usize,
    pub(crate) recursive_total_size: Option<RecursiveTotalSize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListDirectorySummaryLoadRequest {
    pub(crate) path: PathBuf,
    pub(crate) generation: u64,
    pub(crate) include_recursive_total_size: bool,
}

/// 文件夹的摘要（项目数、总大小）。按上级目录分开存、各自共享：后台按文件夹大小排一个目录时只拿走
/// 那一份（加一次引用），排的过程中这边又补到了摘要才复制那一份。
#[derive(Debug, Clone, Default)]
pub(crate) struct ListDirectorySummaryCache {
    directories: HashMap<PathBuf, FolderSummaries>,
}

/// 一个目录下各文件夹（按名字）的摘要。
#[derive(Debug, Clone, Default)]
pub(crate) struct FolderSummaries(Arc<HashMap<OsString, ListDirectorySummaryCacheEntry>>);

impl FolderSummaries {
    pub(crate) fn summary(&self, name: &OsStr) -> Option<ListDirectorySummary> {
        let entry = self.0.get(name)?;
        Some(ListDirectorySummary {
            direct_child_count: entry.direct_child_count?,
            recursive_total_size: entry.recursive_total_size,
        })
    }
}

#[derive(Debug, Clone, Default)]
struct ListDirectorySummaryCacheEntry {
    generation: u64,
    direct_child_count: Option<usize>,
    recursive_total_size: Option<RecursiveTotalSize>,
    direct_child_count_loading: bool,
    direct_child_count_failed: bool,
    recursive_total_size_loading: bool,
    recursive_total_size_failed: bool,
}

impl ListDirectorySummaryCacheEntry {
    fn invalidate(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }
}

impl ListDirectorySummaryCache {
    pub(crate) fn summary_for_path(&self, path: &Path) -> Option<ListDirectorySummary> {
        let (directory, name) = folder_and_name(path);
        self.directories.get(directory)?.summary(name)
    }

    /// `directory` 下各文件夹的摘要（共享，不复制）。
    pub(crate) fn folder_summaries(&self, directory: &Path) -> FolderSummaries {
        self.directories.get(directory).cloned().unwrap_or_default()
    }

    fn entry_mut(&mut self, path: &Path) -> Option<&mut ListDirectorySummaryCacheEntry> {
        let (directory, name) = folder_and_name(path);
        Arc::make_mut(&mut self.directories.get_mut(directory)?.0).get_mut(name)
    }

    fn entry_or_default(&mut self, path: &Path) -> &mut ListDirectorySummaryCacheEntry {
        let (directory, name) = folder_and_name(path);
        let summaries = self.directories.entry(directory.to_path_buf()).or_default();
        Arc::make_mut(&mut summaries.0)
            .entry(name.to_os_string())
            .or_default()
    }

    pub(crate) fn remember_direct_child_count(&mut self, path: PathBuf, direct_child_count: usize) {
        let entry = self.entry_or_default(&path);
        entry.direct_child_count = Some(direct_child_count);
        entry.direct_child_count_loading = false;
        entry.direct_child_count_failed = false;
    }

    pub(crate) fn start_request(
        &mut self,
        path: PathBuf,
        include_recursive_total_size: bool,
    ) -> Option<ListDirectorySummaryLoadRequest> {
        // 只读看要不要发：大多数调用（每次滚动）都不用发，不必为此复制被后台拿着的那一份。
        let (directory, name) = folder_and_name(&path);
        if let Some(entry) = self
            .directories
            .get(directory)
            .and_then(|summaries| summaries.0.get(name))
        {
            let direct_wanted = entry.direct_child_count.is_none()
                && !entry.direct_child_count_failed
                && !entry.direct_child_count_loading;
            let recursive_wanted = include_recursive_total_size
                && entry.recursive_total_size.is_none()
                && !entry.recursive_total_size_failed
                && !entry.recursive_total_size_loading;
            if !direct_wanted && !recursive_wanted {
                return None;
            }
        }
        let entry = self.entry_or_default(&path);
        let direct_child_count_missing =
            entry.direct_child_count.is_none() && !entry.direct_child_count_failed;
        let recursive_total_size_missing = include_recursive_total_size
            && entry.recursive_total_size.is_none()
            && !entry.recursive_total_size_failed;
        let should_start_direct_request =
            direct_child_count_missing && !entry.direct_child_count_loading;
        let should_start_recursive_request =
            recursive_total_size_missing && !entry.recursive_total_size_loading;

        if !should_start_direct_request && !should_start_recursive_request {
            return None;
        }

        if should_start_direct_request {
            entry.direct_child_count_loading = true;
        }
        if should_start_recursive_request {
            entry.recursive_total_size_loading = true;
        }

        Some(ListDirectorySummaryLoadRequest {
            generation: entry.generation,
            path,
            include_recursive_total_size: should_start_recursive_request,
        })
    }

    pub(crate) fn store_summary(
        &mut self,
        request: &ListDirectorySummaryLoadRequest,
        summary: ListDirectorySummary,
    ) -> bool {
        let Some(entry) = self
            .entry_mut(&request.path)
            .filter(|entry| entry.generation == request.generation)
        else {
            return false;
        };
        entry.direct_child_count = Some(summary.direct_child_count);
        entry.direct_child_count_loading = false;
        entry.direct_child_count_failed = false;
        if request.include_recursive_total_size {
            entry.recursive_total_size = summary.recursive_total_size;
            entry.recursive_total_size_loading = false;
            entry.recursive_total_size_failed = false;
        }
        true
    }

    pub(crate) fn store_failure(&mut self, request: &ListDirectorySummaryLoadRequest) -> bool {
        let Some(entry) = self
            .entry_mut(&request.path)
            .filter(|entry| entry.generation == request.generation)
        else {
            return false;
        };
        entry.direct_child_count_loading = false;
        if entry.direct_child_count.is_none() {
            entry.direct_child_count_failed = true;
        }
        if request.include_recursive_total_size {
            entry.recursive_total_size_loading = false;
            entry.recursive_total_size_failed = true;
        }
        true
    }

    /// 作废 `path` 算好的大小；原来有记录（显示的大小因此变成不知道）时返回 true。
    pub(crate) fn invalidate_path(&mut self, path: &Path) -> bool {
        match self.entry_mut(path) {
            Some(entry) => {
                entry.invalidate();
                true
            }
            None => false,
        }
    }

    /// 作废这些路径自己和它们下面的。
    pub(crate) fn invalidate_trees(&mut self, paths: &PathBatch) {
        for (folder, names) in paths.folders() {
            let Some(summaries) = self.directories.get_mut(folder) else {
                continue;
            };
            // 从少的那边查：几万个文件里没几个文件夹，几万个文件夹里也常常只动了一个。
            let known = &summaries.0;
            let stale: Vec<OsString> = match names.len() < known.len() {
                true => names
                    .iter()
                    .filter(|name| known.contains_key(*name))
                    .cloned()
                    .collect(),
                false => known
                    .keys()
                    .filter(|name| names.contains(*name))
                    .cloned()
                    .collect(),
            };
            if stale.is_empty() {
                continue;
            }
            let summaries = Arc::make_mut(&mut summaries.0);
            for name in &stale {
                let summary = summaries.get_mut(name).expect("刚从里面挑出来的");
                summary.invalidate();
            }
        }
        for (directory, summaries) in &mut self.directories {
            if paths.covers(directory) {
                Arc::make_mut(&mut summaries.0)
                    .values_mut()
                    .for_each(ListDirectorySummaryCacheEntry::invalidate);
            }
        }
    }

    // 按存活根裁剪：仅保留等于或在任一存活根之下的键（按路径段比较），
    // 其余整键删除。这是该缓存的内存上界机制，防止键集合随浏览过的
    // 目录数量无限增长；被裁剪的键下次需要时照常重新发起请求。
    pub(crate) fn retain_roots(&mut self, roots: &[PathBuf]) {
        self.directories.retain(|directory, summaries| {
            if roots.iter().any(|root| directory.starts_with(root)) {
                return true;
            }
            // 上级不在任何根下：只有正是某个根的那个文件夹留着。
            if summaries
                .0
                .keys()
                .all(|name| !roots.contains(&directory.join(name)))
            {
                return false;
            }
            Arc::make_mut(&mut summaries.0).retain(|name, _| roots.contains(&directory.join(name)));
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_display_mode_is_item_count() {
        assert_eq!(
            ListDirectorySizeDisplayMode::default(),
            ListDirectorySizeDisplayMode::ItemCount
        );
        assert_eq!(
            ListDirectorySizeDisplayMode::RecursiveTotalSize.toggled(),
            ListDirectorySizeDisplayMode::ItemCount
        );
    }

    #[test]
    fn cache_deduplicates_direct_child_count_request_until_invalidation() {
        let path = PathBuf::from("/workspace/projects");
        let mut cache = ListDirectorySummaryCache::default();

        let first = cache
            .start_request(path.clone(), false)
            .expect("first request");
        assert!(!first.include_recursive_total_size);
        assert!(cache.start_request(path.clone(), false).is_none());

        assert!(cache.store_summary(
            &first,
            ListDirectorySummary {
                direct_child_count: 4,
                recursive_total_size: None,
            }
        ));
        assert_eq!(cache.summary_for_path(&path).unwrap().direct_child_count, 4);
        assert!(cache.start_request(path.clone(), false).is_none());

        cache.invalidate_path(&path);

        let second = cache
            .start_request(path.clone(), false)
            .expect("request after invalidation");
        assert_ne!(first.generation, second.generation);
    }

    #[test]
    fn recursive_request_can_start_while_direct_count_load_is_in_flight() {
        let path = PathBuf::from("/workspace/projects");
        let mut cache = ListDirectorySummaryCache::default();

        let direct_only = cache
            .start_request(path.clone(), false)
            .expect("direct count request");
        let recursive = cache
            .start_request(path.clone(), true)
            .expect("recursive request");

        assert!(!direct_only.include_recursive_total_size);
        assert!(recursive.include_recursive_total_size);
        assert!(cache.start_request(path.clone(), true).is_none());
    }

    #[test]
    fn stale_results_are_ignored_after_invalidation() {
        let path = PathBuf::from("/workspace/projects");
        let mut cache = ListDirectorySummaryCache::default();
        let request = cache
            .start_request(path.clone(), true)
            .expect("initial request");

        cache.invalidate_path(&path);

        assert!(!cache.store_summary(
            &request,
            ListDirectorySummary {
                direct_child_count: 9,
                recursive_total_size: Some(RecursiveTotalSize {
                    bytes: 4096,
                    complete: true,
                }),
            }
        ));
        assert!(cache.summary_for_path(&path).is_none());
    }

    #[test]
    fn failed_request_is_not_retried_until_invalidation() {
        let path = PathBuf::from("/workspace/projects");
        let mut cache = ListDirectorySummaryCache::default();

        let request = cache
            .start_request(path.clone(), true)
            .expect("initial request");
        assert!(cache.store_failure(&request));
        assert!(cache.start_request(path.clone(), true).is_none());

        cache.invalidate_path(&path);

        assert!(cache.start_request(path, true).is_some());
    }

    #[test]
    fn invalidating_subtree_clears_descendants_only() {
        let root = PathBuf::from("/workspace");
        let project = root.join("project");
        let src = project.join("src");
        let nested = src.join("nested");
        let unrelated = root.join("notes");
        let mut cache = ListDirectorySummaryCache::default();

        for path in [
            project.clone(),
            src.clone(),
            nested.clone(),
            unrelated.clone(),
        ] {
            let request = cache
                .start_request(path.clone(), true)
                .expect("initial request");
            assert!(cache.store_summary(
                &request,
                ListDirectorySummary {
                    direct_child_count: 1,
                    recursive_total_size: Some(RecursiveTotalSize {
                        bytes: 128,
                        complete: true,
                    }),
                }
            ));
        }

        cache.invalidate_trees(&PathBatch::from_iter([&src]));

        assert!(cache.summary_for_path(&project).is_some());
        assert!(cache.summary_for_path(&src).is_none());
        assert!(cache.summary_for_path(&nested).is_none());
        assert!(cache.summary_for_path(&unrelated).is_some());
    }

    #[test]
    fn failed_recursive_request_keeps_known_direct_count() {
        let path = PathBuf::from("/workspace/projects");
        let mut cache = ListDirectorySummaryCache::default();
        cache.remember_direct_child_count(path.clone(), 4);

        let request = cache
            .start_request(path.clone(), true)
            .expect("recursive request");
        assert!(cache.store_failure(&request));

        let summary = cache
            .summary_for_path(&path)
            .expect("summary after failure");
        assert_eq!(summary.direct_child_count, 4);
        assert_eq!(summary.recursive_total_size, None);
        assert!(cache.start_request(path, true).is_none());
    }

    /// 扫过的目录数量直接回填：项数已知就不再为它读盘（原来还要为状态栏的总大小把每个子条目
    /// stat 一遍，总大小现在由当前目录的条目求和）。
    #[test]
    fn remembered_count_needs_no_direct_request() {
        let path = PathBuf::from("/workspace/projects");
        let mut cache = ListDirectorySummaryCache::default();
        cache.remember_direct_child_count(path.clone(), 4);

        assert!(cache.start_request(path.clone(), false).is_none());
        assert_eq!(cache.summary_for_path(&path).unwrap().direct_child_count, 4);
    }

    #[test]
    fn retain_roots_keeps_only_keys_under_live_roots() {
        let mut cache = ListDirectorySummaryCache::default();
        let home = PathBuf::from("/home");
        let home_child = PathBuf::from("/home/projects");
        let live = PathBuf::from("/a/b");
        let live_child = PathBuf::from("/a/b/c");
        let prefix_collision = PathBuf::from("/a/bc");
        for path in [&home, &home_child, &live, &live_child, &prefix_collision] {
            cache.remember_direct_child_count(path.clone(), 1);
        }

        cache.retain_roots(&[live.clone()]);

        assert!(cache.summary_for_path(&live).is_some());
        assert!(cache.summary_for_path(&live_child).is_some());
        // /a/bc 不是 /a/b 之下：路径段前缀不得误留。
        assert!(cache.summary_for_path(&prefix_collision).is_none());
        assert!(cache.summary_for_path(&home).is_none());
        assert!(cache.summary_for_path(&home_child).is_none());

        // 空存活集清空全部键，缓存回到空态。
        cache.retain_roots(&[]);
        assert!(cache.summary_for_path(&live).is_none());
    }
}
