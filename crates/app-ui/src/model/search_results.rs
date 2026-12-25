//! 搜索位置上的结果：命中转成标签的普通条目（列表、网格、选择、拖动、重命名都按普通
//! 文件处理），条目装不下的摘要与高亮记在搜索状态的详情里，两边在这里一起变。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use file_operations::{path_after_completed_migrations, CompletedPathMigrations};
use file_search::{SearchQuery, SearchResultBatch};
use tokio_util::sync::CancellationToken;

use super::browser_panes::BrowserTab;
use super::search::{
    DirectoryFallbackOutcome, FoundEntries, IndexedSearchRequest, SearchHitsPlacement, SearchRunId,
    SearchWorkspaceState,
};
use super::DirectoryCollectionPhase;

impl BrowserTab {
    /// 发起一次新查询：旧结果留着，第一页到了才换。
    pub(crate) fn begin_search_query(
        &mut self,
        query: SearchQuery,
    ) -> Option<(IndexedSearchRequest, CancellationToken)> {
        Some(self.location.search_mut()?.begin_indexed_query(query))
    }

    /// 还有下一页且没在等时发起下一页。
    pub(crate) fn begin_next_search_page(
        &mut self,
    ) -> Option<(IndexedSearchRequest, SearchQuery, CancellationToken)> {
        let loaded = self.entries.len();
        let search = self.location.search_mut()?;
        if !search.indexed_next_page_is_available(loaded) {
            return None;
        }
        search.begin_next_indexed_page()
    }

    /// 收下索引的一页；不是这个标签在等的回信时返回 false。
    pub(crate) fn accept_search_batch(
        &mut self,
        request: IndexedSearchRequest,
        batch: SearchResultBatch,
    ) -> bool {
        let Some(search) = self
            .location
            .search_mut()
            .filter(|search| search.accepts_indexed_outcome(request))
        else {
            return false;
        };
        let (placement, found) = search.accept_indexed_batch(batch);
        self.place_found(placement, found);
        true
    }

    pub(crate) fn accept_search_failure(&mut self, message: String) {
        if let Some(search) = self.location.search_mut() {
            search.apply_indexed_failure(message);
        }
        self.drop_previous_results();
    }

    pub(crate) fn accept_search_cancellation(&mut self, request: IndexedSearchRequest) {
        if let Some(search) = self.location.search_mut() {
            search.apply_indexed_cancellation(request);
        }
        self.drop_previous_results();
    }

    /// 这一次一批结果都没来就结束了：标签上还是上一次的，不再算数。
    fn drop_previous_results(&mut self) {
        let ended_empty = self
            .location
            .search_mut()
            .is_some_and(SearchWorkspaceState::ends_without_results);
        if ended_empty {
            self.clear_search_entries();
        }
    }

    /// 本地回退扫描的一批结果，接在后面。
    pub(crate) fn accept_fallback_entries(&mut self, run: SearchRunId, found: FoundEntries) {
        let Some(search) = self
            .location
            .search_mut()
            .filter(|search| search.accepts_directory_fallback(run))
        else {
            return;
        };
        let placement = search.accept_directory_batch();
        self.place_found(placement, found);
    }

    pub(crate) fn finish_fallback_search(
        &mut self,
        run: SearchRunId,
        outcome: DirectoryFallbackOutcome,
    ) {
        if let Some(search) = self
            .location
            .search_mut()
            .filter(|search| search.accepts_directory_fallback(run))
        {
            search.finish_directory_fallback(outcome);
            self.drop_previous_results();
        }
    }

    /// 清空输入或筛选失效：结果清空，留在搜索里。
    pub(crate) fn clear_search_query(&mut self) {
        if let Some(search) = self.location.search_mut() {
            search.clear_query();
            self.clear_search_entries();
        }
    }

    pub(crate) fn reject_search_query(&mut self, message: String) {
        if let Some(search) = self.location.search_mut() {
            search.reject_query(message);
            self.clear_search_entries();
        }
    }

    /// 这些路径（及它们下面的结果）已被删除：从结果里拿掉，详情和选择一起收掉。
    /// 有结果被拿掉时返回 true。
    pub(crate) fn remove_search_results(&mut self, removed: &[PathBuf]) -> bool {
        let Some(search) = self.location.search_mut() else {
            return false;
        };
        // 逐条比是结果数乘删掉的个数：搜出几千个全删时界面卡几秒。
        let removed: HashSet<&Path> = removed.iter().map(PathBuf::as_path).collect();
        let is_removed = |path: &Path| path.ancestors().any(|around| removed.contains(around));
        if !self.entries.iter().any(|entry| is_removed(entry.path())) {
            return false;
        }
        search.details_mut().retain(|path, _| !is_removed(path));
        self.entries
            .make_mut()
            .retain(|entry| !is_removed(entry.path()));
        self.retain_direct_entry_selection();
        true
    }

    /// 在本软件里改了标签：结果不受监视，按写完的报告换上新标签。有改动时返回 true。
    pub(crate) fn retag_search_results(
        &mut self,
        changed: &[(PathBuf, Vec<file_core::Tag>)],
    ) -> bool {
        let changed: HashMap<&Path, &Vec<file_core::Tag>> = changed
            .iter()
            .map(|(path, tags)| (path.as_path(), tags))
            .collect();
        if self.location.search().is_none()
            || !self
                .entries
                .iter()
                .any(|entry| changed.contains_key(entry.path()))
        {
            return false;
        }
        for entry in self.entries.make_mut() {
            if let Some(tags) = changed.get(entry.path()) {
                *entry = entry.with_tags(tags.to_vec());
            }
        }
        true
    }

    /// 改名或移动后结果跟着走：条目路径、详情、选择、起点文件夹都换成新路径，名字高亮按
    /// 新名字重算。
    pub(super) fn migrate_search_results(&mut self, migrations: &CompletedPathMigrations) {
        let Some(search) = self.location.search_mut() else {
            return;
        };
        search.root.migrate_origin(migrations);
        let mut moved = Vec::new();
        for entry in self.entries.make_mut() {
            let migrated = path_after_completed_migrations(entry.path(), migrations);
            if migrated == entry.path() {
                continue;
            }
            let previous = entry.path().to_path_buf();
            entry.relocate(migrated);
            moved.push((
                previous,
                entry.path().to_path_buf(),
                entry.name().to_string_lossy().into_owned(),
            ));
        }
        search.migrate_details(moved);
        for path in self
            .selected
            .iter_mut()
            .chain(self.selection_anchor.iter_mut())
        {
            *path = path_after_completed_migrations(path, migrations);
        }
        let migrated_selection = self
            .selected_paths
            .iter()
            .map(|path| path_after_completed_migrations(path, migrations))
            .collect();
        self.selected_paths.replace(migrated_selection);
    }

    fn clear_search_entries(&mut self) {
        if let Some(search) = self.location.search_mut() {
            search.details_mut().clear();
        }
        self.entries.make_mut().clear();
        self.clear_selection();
        self.directory_collection_phase = DirectoryCollectionPhase::Ready;
    }

    fn place_found(&mut self, placement: SearchHitsPlacement, found: FoundEntries) {
        let Some(search) = self.location.search_mut() else {
            return;
        };
        let details = search.details_mut();
        let listing = self.entries.make_mut();
        if placement == SearchHitsPlacement::Replace {
            details.clear();
            listing.clear();
        }
        details.extend(found.details);
        listing.extend(found.entries);
        self.directory_collection_phase = DirectoryCollectionPhase::Ready;
        self.retain_direct_entry_selection();
    }
}

#[cfg(test)]
#[path = "search_results_tests.rs"]
mod tests;
