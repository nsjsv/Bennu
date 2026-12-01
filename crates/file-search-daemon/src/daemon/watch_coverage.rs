use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::SyncSender;
use std::sync::Arc;

use crate::config::{SearchExcludeRules, SearchIndexConfig, SearchTraversalDecision};
use crate::database::{SearchDatabase, MAX_KNOWN_ENTRY_PAGE_ENTRIES};
use crate::error::SearchResult;
use crate::filesystem::{FilesystemObservation, LocalFilesystemBoundary};
use crate::model::SearchFileKind;

use super::bounded_paths::estimated_path_bytes;
use super::inotify_watch::InotifyDirectories;
use super::watch_budget_patrol::WatchBudgetPatrol;
use super::watch_ingress::{IngressMessage, WatchOverflowState};

const TARGET_REGISTERED_DIRECTORIES: usize = 96_000;
const RESERVED_SYSTEM_WATCHES: usize = 16_384;
const MAX_COVERAGE_GAPS: usize = 256;
const MAX_COVERAGE_GAP_BYTES: usize = 262_144;
const MAX_COVERAGE_MESSAGE_BYTES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum WatchCoverageHealth {
    Healthy,
    HybridPatrol { root_count: usize },
    Incomplete { gap_count: usize, message: String },
    BackendUnavailable { message: String },
}

pub(super) struct WatchCoverageRefresh {
    pub(super) repair_paths: Vec<PathBuf>,
    pub(super) patrol_paths: Vec<PathBuf>,
    pub(super) health: WatchCoverageHealth,
}

/// 被监听目录的登记与内核监听。登记只有一份，在后端里：覆盖逻辑判重、修剪、巡检跳过都问它。
pub(super) trait DirectoryWatchBackend {
    fn is_watched(&self, directory: &Path) -> bool;
    fn watch_directory(&mut self, directory: &Path) -> io::Result<()>;
    /// 撤掉 `scope` 本身和它下面全部已监听的目录。
    fn unwatch_scope(&mut self, scope: &Path);
    fn watched_count(&self) -> usize;
}

pub(super) struct RecommendedWatchCoverage {
    inner: DirectoryWatchCoverage<InotifyDirectories>,
    database_path: PathBuf,
    budget_patrol: WatchBudgetPatrol,
}

impl RecommendedWatchCoverage {
    pub(super) fn create(
        config: SearchIndexConfig,
        database_path: PathBuf,
        event_sender: SyncSender<IngressMessage>,
        overflow_state: Arc<WatchOverflowState>,
    ) -> SearchResult<Self> {
        let backend = InotifyDirectories::spawn(event_sender, overflow_state)?;
        let budget_patrol = WatchBudgetPatrol::open(&database_path)?;
        Ok(Self {
            inner: DirectoryWatchCoverage::new(backend, config),
            database_path,
            budget_patrol,
        })
    }

    pub(super) fn initialize(&mut self) -> SearchResult<WatchCoverageRefresh> {
        let refresh = self.restore_snapshot_directories()?;
        tracing::info!(
            target: "file_search::watch",
            event = "watch_coverage_initialized",
            registered_directories = self.inner.backend.watched_count(),
            registered_tree_bytes = self.inner.backend.heap_bytes(),
            hybrid_roots = self.inner.watch_budget_overflow_roots.len(),
            health = ?refresh.health,
            "filesystem watch coverage initialized"
        );
        Ok(refresh)
    }

    pub(super) fn restore_snapshot_directories(&mut self) -> SearchResult<WatchCoverageRefresh> {
        let previous_gaps = self.inner.current_gaps();
        let previous_gap_messages = self.inner.current_gap_messages();
        self.inner.begin_snapshot_restore();
        self.inner.register_roots();
        let database = match SearchDatabase::open_read_only(&self.database_path) {
            Ok(database) => database,
            Err(error) => {
                self.inner.restore_previous_gaps(&previous_gap_messages);
                return Err(error);
            }
        };
        let mut after_path = None;
        loop {
            let page = match database
                .directory_snapshot_paths_page(after_path.as_deref(), MAX_KNOWN_ENTRY_PAGE_ENTRIES)
            {
                Ok(page) => page,
                Err(error) => {
                    self.inner.restore_previous_gaps(&previous_gap_messages);
                    return Err(error);
                }
            };
            if page.is_empty() {
                break;
            }
            after_path = page.last().cloned();
            self.inner.register_snapshot_directories(page);
        }
        self.inner.backend.shrink_to_fit();
        tracing::debug!(
            target: "file_search::watch",
            event = "watch_coverage_restored",
            registered_directories = self.inner.backend.watched_count(),
            registered_tree_bytes = self.inner.backend.heap_bytes(),
            "filesystem watch coverage restored from directory snapshots"
        );
        Ok(self.inner.finish_refresh(previous_gaps))
    }

    pub(super) fn next_watch_budget_patrol(&mut self) -> SearchResult<Vec<PathBuf>> {
        let backend = &self.inner.backend;
        self.budget_patrol
            .next_directories(&self.inner.watch_budget_overflow_roots, |directory| {
                backend.is_watched(directory)
            })
    }

    pub(super) fn refresh_changed_paths(
        &mut self,
        changed_paths: &[PathBuf],
    ) -> WatchCoverageRefresh {
        self.inner.refresh_changed_paths(changed_paths)
    }

    pub(super) fn retry_gaps(&mut self) -> WatchCoverageRefresh {
        self.inner.retry_gaps()
    }

    pub(super) fn mark_backend_unavailable(&mut self, message: impl Into<String>) {
        self.inner.backend_failure = Some(bounded_message(message.into()));
    }

    pub(super) fn health(&self) -> WatchCoverageHealth {
        self.inner.health()
    }

    pub(super) fn has_gaps(&self) -> bool {
        !self.inner.coverage_gaps.is_empty()
    }

    pub(super) fn needs_budget_patrol(&self) -> bool {
        !self.inner.watch_budget_overflow_roots.is_empty()
    }
}

struct BoundedCoverageGaps {
    entries: BTreeMap<PathBuf, String>,
    estimated_bytes: usize,
    max_entries: usize,
    max_estimated_bytes: usize,
}

impl BoundedCoverageGaps {
    fn new(max_entries: usize, max_estimated_bytes: usize) -> Self {
        Self {
            entries: BTreeMap::new(),
            estimated_bytes: 0,
            max_entries,
            max_estimated_bytes,
        }
    }

    fn insert(&mut self, path: PathBuf, message: String) -> Result<(), ()> {
        let message = bounded_message(message);
        if let Some(previous_message) = self.entries.get_mut(&path) {
            let next_bytes = self
                .estimated_bytes
                .saturating_sub(previous_message.len())
                .saturating_add(message.len());
            if next_bytes > self.max_estimated_bytes {
                return Err(());
            }
            self.estimated_bytes = next_bytes;
            *previous_message = message;
            return Ok(());
        }

        let entry_bytes = estimated_path_bytes(&path).saturating_add(message.len());
        let next_bytes = self.estimated_bytes.saturating_add(entry_bytes);
        if self.entries.len() >= self.max_entries || next_bytes > self.max_estimated_bytes {
            return Err(());
        }
        self.entries.insert(path, message);
        self.estimated_bytes = next_bytes;
        Ok(())
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.estimated_bytes = 0;
    }

    fn remove(&mut self, path: &Path) -> Option<String> {
        let message = self.entries.remove(path)?;
        self.estimated_bytes = self
            .estimated_bytes
            .saturating_sub(estimated_path_bytes(path).saturating_add(message.len()));
        Some(message)
    }

    fn keys(&self) -> impl Iterator<Item = &PathBuf> {
        self.entries.keys()
    }

    fn contains_key(&self, path: &Path) -> bool {
        self.entries.contains_key(path)
    }

    fn retain(&mut self, mut retain_entry: impl FnMut(&Path) -> bool) {
        let removed_paths = self
            .entries
            .keys()
            .filter(|path| !retain_entry(path))
            .cloned()
            .collect::<Vec<_>>();
        for removed_path in removed_paths {
            self.remove(&removed_path);
        }
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatchRegistration {
    Ready,
    Failed,
    CapacityReached,
}

struct DirectoryWatchCoverage<Backend> {
    backend: Backend,
    config: SearchIndexConfig,
    rules: SearchExcludeRules,
    max_watches: usize,
    coverage_gaps: BoundedCoverageGaps,
    watch_budget_overflow_roots: BTreeMap<PathBuf, PathBuf>,
    gap_budget_exceeded_roots: BTreeSet<PathBuf>,
    backend_failure: Option<String>,
}

impl<Backend: DirectoryWatchBackend> DirectoryWatchCoverage<Backend> {
    fn new(backend: Backend, config: SearchIndexConfig) -> Self {
        Self {
            rules: SearchExcludeRules::from_index_config(&config)
                .expect("search index configuration must be validated before watch setup"),
            backend,
            config,
            max_watches: recommended_watch_limit(),
            coverage_gaps: BoundedCoverageGaps::new(MAX_COVERAGE_GAPS, MAX_COVERAGE_GAP_BYTES),
            watch_budget_overflow_roots: BTreeMap::new(),
            gap_budget_exceeded_roots: BTreeSet::new(),
            backend_failure: None,
        }
    }

    fn begin_snapshot_restore(&mut self) {
        self.watch_budget_overflow_roots.clear();
        self.gap_budget_exceeded_roots.clear();
        self.coverage_gaps.clear();
    }

    fn restore_previous_gaps(&mut self, previous_gaps: &BTreeMap<PathBuf, String>) {
        for (gap, message) in previous_gaps {
            if !self.coverage_gaps.entries.contains_key(gap) {
                self.record_gap(gap.clone(), message.clone());
            }
        }
    }

    fn register_roots(&mut self) {
        self.backend_failure = None;
        let roots = self.config.available_roots().cloned().collect::<Vec<_>>();
        for root in roots {
            self.refresh_path(&root);
        }
    }

    fn register_snapshot_directories(&mut self, directories: Vec<PathBuf>) {
        for directory in directories {
            if self.config.path_is_available(&directory) {
                self.register_directory(&directory);
            }
        }
    }

    fn refresh_changed_paths(&mut self, changed_paths: &[PathBuf]) -> WatchCoverageRefresh {
        let previous_gaps = self.current_gaps();
        for changed_path in changed_paths {
            self.refresh_event_path(changed_path);
        }
        self.finish_refresh(previous_gaps)
    }

    fn retry_gaps(&mut self) -> WatchCoverageRefresh {
        let previous_gaps = self.current_gaps();
        let retry_paths = previous_gaps.iter().cloned().collect::<Vec<_>>();
        for retry_path in retry_paths {
            self.refresh_event_path(&retry_path);
        }
        self.finish_refresh(previous_gaps)
    }

    /// 事件或缺口重试带来的路径。目录这次才监听上（新建、移入、之前没监听成）时，它里面在
    /// 监听生效前就有的子目录不会再有事件——一次建一串目录、整棵移进来都是这样——顺着监听上。
    /// 维护工作因此不必在每次目录变化后从快照重读全部目录。
    fn refresh_event_path(&mut self, path: &Path) {
        let subtree_unwatched =
            !self.backend.is_watched(path) || self.coverage_gaps.contains_key(path);
        self.refresh_path(path);
        if subtree_unwatched && self.backend.is_watched(path) {
            self.watch_existing_subdirectories(path);
        }
    }

    /// 只看目录（目录项自带类型，文件不 stat），规则与爬虫共用 `directory_traversal_decision`，
    /// 不跨设备。
    fn watch_existing_subdirectories(&mut self, directory: &Path) {
        let Some(root) = self.config.owning_root(directory).map(Path::to_path_buf) else {
            return;
        };
        let Ok(root_device) = std::fs::symlink_metadata(&root).map(|metadata| metadata.dev())
        else {
            return;
        };
        let mut unvisited = vec![directory.to_path_buf()];
        while let Some(parent) = unvisited.pop() {
            let entries = match std::fs::read_dir(&parent) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    self.record_gap(parent, error.to_string());
                    continue;
                }
            };
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let path = entry.path();
                if self.rules.directory_traversal_decision(&root, &path)
                    != SearchTraversalDecision::Included
                    || !entry
                        .metadata()
                        .is_ok_and(|metadata| metadata.dev() == root_device)
                {
                    continue;
                }
                match self.register_directory(&path) {
                    WatchRegistration::Ready => unvisited.push(path),
                    WatchRegistration::Failed => {}
                    WatchRegistration::CapacityReached => return,
                }
            }
        }
    }

    fn current_gaps(&self) -> BTreeSet<PathBuf> {
        self.coverage_gaps.keys().cloned().collect()
    }

    fn current_gap_messages(&self) -> BTreeMap<PathBuf, String> {
        self.coverage_gaps.entries.clone()
    }

    fn finish_refresh(&self, previous_gaps: BTreeSet<PathBuf>) -> WatchCoverageRefresh {
        let current_gaps = self.current_gaps();
        let repair_paths = previous_gaps.difference(&current_gaps).cloned().collect();
        let patrol_paths = current_gaps.into_iter().collect::<Vec<_>>();
        WatchCoverageRefresh {
            repair_paths,
            patrol_paths,
            health: self.health(),
        }
    }

    fn refresh_path(&mut self, path: &Path) {
        let Some(root) = self.config.owning_root(path).map(Path::to_path_buf) else {
            return;
        };
        if !self.config.path_is_available(path) {
            self.prune_scope(&root);
            return;
        }

        let boundary = match LocalFilesystemBoundary::observe(&root, &self.rules) {
            Ok(FilesystemObservation::Complete(boundary)) => boundary,
            Ok(FilesystemObservation::Inaccessible { scope }) => {
                self.record_gap(scope, "search root is inaccessible");
                return;
            }
            Ok(FilesystemObservation::Missing { scope }) => {
                self.prune_scope(&scope);
                self.record_gap(scope, "search root is missing");
                return;
            }
            Ok(FilesystemObservation::PolicyExcluded { scope })
            | Ok(FilesystemObservation::DelegatedToNestedRoot { scope }) => {
                self.prune_scope(&scope);
                return;
            }
            Err(error) => {
                self.record_gap(root, error.to_string());
                return;
            }
        };

        match boundary.inspect_path(path) {
            Ok(FilesystemObservation::Complete(entry)) => {
                self.coverage_gaps.remove(path);
                if entry.kind() == SearchFileKind::Directory {
                    self.register_directory(path);
                } else {
                    self.prune_scope(path);
                }
            }
            Ok(FilesystemObservation::Inaccessible { scope }) => {
                self.record_gap(scope, "directory is inaccessible");
            }
            Ok(FilesystemObservation::Missing { scope })
            | Ok(FilesystemObservation::PolicyExcluded { scope })
            | Ok(FilesystemObservation::DelegatedToNestedRoot { scope }) => {
                self.prune_scope(&scope);
            }
            Err(error) => self.record_gap(path.to_path_buf(), error.to_string()),
        }
    }

    fn register_directory(&mut self, directory: &Path) -> WatchRegistration {
        if self.backend.is_watched(directory) {
            self.coverage_gaps.remove(directory);
            return WatchRegistration::Ready;
        }
        // 每个目录在树里只占自己的名字（不超过 NAME_MAX），按条数封顶就封住了内存。
        if self.backend.watched_count() >= self.max_watches {
            self.record_watch_budget_overflow(directory);
            return WatchRegistration::CapacityReached;
        }
        match self.backend.watch_directory(directory) {
            Ok(()) => {
                self.coverage_gaps.remove(directory);
                WatchRegistration::Ready
            }
            Err(error) => {
                self.record_gap(directory.to_path_buf(), error.to_string());
                WatchRegistration::Failed
            }
        }
    }

    fn prune_scope(&mut self, scope: &Path) {
        self.backend.unwatch_scope(scope);
        self.coverage_gaps
            .retain(|gap| gap != scope && !gap.starts_with(scope));
    }

    fn record_gap(&mut self, scope: PathBuf, message: impl Into<String>) {
        if self
            .coverage_gaps
            .insert(scope.clone(), message.into())
            .is_err()
        {
            self.record_gap_budget_overflow(&scope);
        }
    }

    fn health(&self) -> WatchCoverageHealth {
        if let Some(message) = &self.backend_failure {
            return WatchCoverageHealth::BackendUnavailable {
                message: message.clone(),
            };
        }
        if !self.gap_budget_exceeded_roots.is_empty() {
            return WatchCoverageHealth::Incomplete {
                gap_count: self
                    .coverage_gaps
                    .len()
                    .saturating_add(self.gap_budget_exceeded_roots.len()),
                message: format!(
                    "search watch failures exceeded bounded diagnostics for {} roots",
                    self.gap_budget_exceeded_roots.len()
                ),
            };
        }
        if !self.coverage_gaps.is_empty() {
            return WatchCoverageHealth::Incomplete {
                gap_count: self.coverage_gaps.len(),
                message: format!(
                    "{} search directory watches are unavailable; retrying with targeted patrol",
                    self.coverage_gaps.len()
                ),
            };
        }
        if !self.watch_budget_overflow_roots.is_empty() {
            return WatchCoverageHealth::HybridPatrol {
                root_count: self.watch_budget_overflow_roots.len(),
            };
        }
        WatchCoverageHealth::Healthy
    }

    fn record_watch_budget_overflow(&mut self, path: &Path) {
        let Some(root) = self.containing_root(path) else {
            return;
        };
        self.watch_budget_overflow_roots
            .entry(root)
            .or_insert_with(|| path.to_path_buf());
    }

    fn record_gap_budget_overflow(&mut self, path: &Path) {
        if let Some(root) = self.containing_root(path) {
            self.gap_budget_exceeded_roots.insert(root);
        } else {
            self.gap_budget_exceeded_roots
                .extend(self.config.available_roots().cloned());
        }
    }

    fn containing_root(&self, path: &Path) -> Option<PathBuf> {
        self.config
            .path_is_available(path)
            .then(|| self.config.owning_root(path).map(Path::to_path_buf))
            .flatten()
    }
}

fn recommended_watch_limit() -> usize {
    std::fs::read_to_string("/proc/sys/fs/inotify/max_user_watches")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .map(watch_limit_for)
        .unwrap_or(TARGET_REGISTERED_DIRECTORIES)
}

fn watch_limit_for(system_limit: usize) -> usize {
    system_limit
        .saturating_sub(RESERVED_SYSTEM_WATCHES)
        .clamp(1, TARGET_REGISTERED_DIRECTORIES)
}

fn bounded_message(mut message: String) -> String {
    if message.len() <= MAX_COVERAGE_MESSAGE_BYTES {
        return message;
    }
    let mut boundary = MAX_COVERAGE_MESSAGE_BYTES;
    while !message.is_char_boundary(boundary) {
        boundary -= 1;
    }
    message.truncate(boundary);
    message
}

#[cfg(test)]
#[path = "watch_coverage_tests.rs"]
mod tests;
