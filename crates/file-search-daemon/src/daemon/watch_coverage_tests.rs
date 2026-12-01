use std::collections::BTreeSet;
use std::io;

use tempfile::tempdir;

use super::*;

#[derive(Default)]
struct RecordingBackend {
    watched: BTreeSet<PathBuf>,
    failing_paths: BTreeSet<PathBuf>,
    unwatched: Vec<PathBuf>,
}

impl DirectoryWatchBackend for RecordingBackend {
    fn is_watched(&self, directory: &Path) -> bool {
        self.watched.contains(directory)
    }

    fn watch_directory(&mut self, path: &Path) -> io::Result<()> {
        if self.failing_paths.contains(path) {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        self.watched.insert(path.to_path_buf());
        Ok(())
    }

    fn unwatch_scope(&mut self, scope: &Path) {
        let mut removed = self
            .watched
            .iter()
            .filter(|directory| directory.starts_with(scope))
            .cloned()
            .collect::<Vec<_>>();
        removed.sort_unstable();
        for directory in removed.into_iter().rev() {
            self.watched.remove(&directory);
            self.unwatched.push(directory);
        }
    }

    fn watched_count(&self) -> usize {
        self.watched.len()
    }
}

fn config_for(root: &Path) -> SearchIndexConfig {
    SearchIndexConfig {
        roots: vec![root.to_path_buf()],
        excluded_paths: Vec::new(),
        unavailable_roots: Vec::new(),
        content_indexing_enabled: true,
        max_extract_bytes: 1024,
    }
}

#[test]
fn startup_registers_roots_and_persisted_directories_without_walking() {
    let directory = tempdir().unwrap();
    let visible = directory.path().join("visible");
    let nested = visible.join("nested");
    std::fs::create_dir_all(&nested).unwrap();

    let mut coverage =
        DirectoryWatchCoverage::new(RecordingBackend::default(), config_for(directory.path()));
    coverage.register_roots();
    coverage.register_snapshot_directories(vec![visible.clone(), nested.clone()]);

    assert!(coverage.backend.is_watched(directory.path()));
    assert!(coverage.backend.is_watched(&visible));
    assert!(coverage.backend.is_watched(&nested));
}

/// 一次建好一串目录（或整棵移进来）时只有最上面那层有事件：它这次才监听上，里面已有的子目录
/// 跟着监听上，按爬虫的规则跳过隐藏目录和忽略的目录；已经监听着的目录再变，不重走子树。
#[test]
fn a_newly_watched_directory_brings_its_existing_subdirectories() {
    let directory = tempdir().unwrap();
    let created = directory.path().join("created");
    let deep = created.join("year/month");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::create_dir_all(created.join(".hidden/inner")).unwrap();
    std::fs::create_dir_all(created.join("node_modules/pkg")).unwrap();
    std::fs::write(created.join("year/notes.txt"), "body").unwrap();
    let mut coverage =
        DirectoryWatchCoverage::new(RecordingBackend::default(), config_for(directory.path()));
    coverage.register_roots();

    coverage.refresh_changed_paths(std::slice::from_ref(&created));

    assert_eq!(
        coverage.backend.watched,
        BTreeSet::from([
            directory.path().to_path_buf(),
            created.clone(),
            created.join("year"),
            deep.clone(),
        ])
    );

    let later = created.join("later");
    std::fs::create_dir(&later).unwrap();
    coverage.refresh_changed_paths(std::slice::from_ref(&created));
    assert!(!coverage.backend.is_watched(&later));
}

#[test]
fn pruning_unwatches_nested_directories_before_their_parent() {
    let directory = tempdir().unwrap();
    let child = directory.path().join("child");
    let nested = child.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    let mut coverage =
        DirectoryWatchCoverage::new(RecordingBackend::default(), config_for(directory.path()));

    coverage.register_roots();
    coverage.register_snapshot_directories(vec![child.clone(), nested.clone()]);
    coverage.prune_scope(directory.path());

    assert_eq!(
        coverage.backend.unwatched,
        vec![nested, child, directory.path().to_path_buf()]
    );
}

#[test]
fn interrupted_snapshot_restore_keeps_previous_gaps_retryable() {
    let directory = tempdir().unwrap();
    let missing = directory.path().join("missing");
    let mut coverage =
        DirectoryWatchCoverage::new(RecordingBackend::default(), config_for(directory.path()));
    coverage.record_gap(missing.clone(), "backend unavailable");
    let previous_gaps = coverage.current_gap_messages();

    coverage.begin_snapshot_restore();
    coverage.restore_previous_gaps(&previous_gaps);

    assert_eq!(coverage.current_gaps(), BTreeSet::from([missing.clone()]));
    assert_eq!(
        coverage.coverage_gaps.entries[&missing],
        "backend unavailable"
    );
}

#[test]
fn one_directory_watch_failure_does_not_discard_sibling_coverage() {
    let directory = tempdir().unwrap();
    let denied = directory.path().join("denied");
    let healthy = directory.path().join("healthy");
    std::fs::create_dir_all(&denied).unwrap();
    std::fs::create_dir_all(&healthy).unwrap();
    let mut backend = RecordingBackend::default();
    backend.failing_paths.insert(denied.clone());

    let mut coverage = DirectoryWatchCoverage::new(backend, config_for(directory.path()));
    coverage.register_roots();
    coverage.register_snapshot_directories(vec![denied.clone(), healthy.clone()]);

    assert!(coverage.backend.is_watched(&healthy));
    assert!(!coverage.backend.is_watched(&denied));
    assert!(coverage.coverage_gaps.contains_key(&denied));
}

#[test]
fn successful_retry_clears_gap_and_requests_a_repair_scan() {
    let directory = tempdir().unwrap();
    let denied = directory.path().join("denied");
    std::fs::create_dir_all(&denied).unwrap();
    let mut backend = RecordingBackend::default();
    backend.failing_paths.insert(denied.clone());
    let mut coverage = DirectoryWatchCoverage::new(backend, config_for(directory.path()));
    coverage.register_snapshot_directories(vec![denied.clone()]);

    coverage.backend.failing_paths.remove(&denied);
    let refresh = coverage.retry_gaps();

    assert_eq!(refresh.health, WatchCoverageHealth::Healthy);
    assert_eq!(refresh.repair_paths, vec![denied.clone()]);
    assert!(coverage.backend.is_watched(&denied));
}

#[test]
fn watch_failure_budget_stays_degraded_and_is_not_hybrid_patrol() {
    let directory = tempdir().unwrap();
    let first = directory.path().join("first");
    let second = directory.path().join("second");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    let mut backend = RecordingBackend::default();
    backend
        .failing_paths
        .extend([first.clone(), second.clone()]);
    let mut coverage = DirectoryWatchCoverage::new(backend, config_for(directory.path()));
    coverage.coverage_gaps = BoundedCoverageGaps::new(1, usize::MAX);

    coverage.register_snapshot_directories(vec![first.clone(), second.clone()]);

    assert!(coverage.watch_budget_overflow_roots.is_empty());
    assert_eq!(
        coverage.gap_budget_exceeded_roots,
        BTreeSet::from([directory.path().to_path_buf()])
    );
    assert!(matches!(
        coverage.health(),
        WatchCoverageHealth::Incomplete { .. }
    ));

    coverage.backend.failing_paths.clear();
    let previous_gaps = coverage.current_gaps();
    coverage.begin_snapshot_restore();
    coverage.register_roots();
    coverage.register_snapshot_directories(vec![first.clone(), second]);
    let refresh = coverage.finish_refresh(previous_gaps);

    assert_eq!(refresh.health, WatchCoverageHealth::Healthy);
    assert_eq!(refresh.repair_paths, vec![first]);
    assert!(coverage.gap_budget_exceeded_roots.is_empty());
}

#[test]
fn directory_registration_capacity_uses_hybrid_patrol_without_growing_paths() {
    let directory = tempdir().unwrap();
    let child = directory.path().join("child");
    std::fs::create_dir_all(&child).unwrap();
    let mut coverage =
        DirectoryWatchCoverage::new(RecordingBackend::default(), config_for(directory.path()));
    coverage.max_watches = 1;

    coverage.register_roots();
    coverage.register_snapshot_directories(vec![child.clone()]);

    assert_eq!(coverage.backend.watched_count(), 1);
    assert_eq!(
        coverage.watch_budget_overflow_roots,
        BTreeMap::from([(directory.path().to_path_buf(), child)])
    );
    let refresh = coverage.finish_refresh(BTreeSet::new());
    assert!(refresh.patrol_paths.is_empty());
    assert_eq!(
        refresh.health,
        WatchCoverageHealth::HybridPatrol { root_count: 1 }
    );
}

#[test]
fn watch_budget_covers_the_observed_seventy_eight_thousand_directories() {
    assert_eq!(watch_limit_for(524_288), TARGET_REGISTERED_DIRECTORIES);
    assert!(watch_limit_for(524_288) >= 78_710);
    assert_eq!(watch_limit_for(100_000), 100_000 - RESERVED_SYSTEM_WATCHES);
    assert_eq!(watch_limit_for(RESERVED_SYSTEM_WATCHES), 1);
}
