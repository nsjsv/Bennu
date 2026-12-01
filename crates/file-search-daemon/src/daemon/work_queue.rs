use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::error::SearchResult;

use super::bounded_paths::BoundedPathSet;
use super::daemon_core_stopped;
use super::lifecycle::IndexCompleteness;

pub(super) const DIRTY_ROOT_QUIET_WINDOW: Duration = Duration::from_secs(2);
pub(super) const DIRTY_ROOT_RETRY_BASE: Duration = Duration::from_secs(30);
pub(super) const DIRTY_ROOT_RETRY_MAX: Duration = Duration::from_secs(30 * 60);
pub(super) const WATCH_BUDGET_PATROL_INTERVAL: Duration = Duration::from_secs(5);
const MAX_PENDING_LOCAL_PATHS: usize = 2_048;
const MAX_PENDING_LOCAL_PATH_BYTES: usize = 1_048_576;
const MAX_PENDING_COVERAGE_SCOPES: usize = 256;
const MAX_PENDING_COVERAGE_SCOPE_BYTES: usize = 262_144;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DaemonWorkRequest {
    StartupCheck,
    ChangedPaths {
        changed_paths: Vec<PathBuf>,
    },
    CoverageRepair {
        scopes: Vec<PathBuf>,
    },
    WatchBudgetPatrol {
        directories: Vec<PathBuf>,
    },
    DirtyRootRecovery {
        roots: Vec<PathBuf>,
    },
    /// 补建一页冷却已到期的正文；路径由 writer 从持久的冷却记录里取。
    ContentRefresh,
    Shutdown,
}

impl DaemonWorkRequest {
    /// 这件工作找到的新目录有没有经过监听事件。事件带来的目录，接入线程在交出时已连同里面已有
    /// 的子目录监听上；启动核对、溢出重查、缺口修复、超预算巡检找到的目录没有事件，做完要按快照
    /// 补监听——它们本身就是整树或整批核对，补监听不会让小改动变贵。
    pub(super) fn finds_directories_without_events(&self) -> bool {
        match self {
            Self::StartupCheck
            | Self::DirtyRootRecovery { .. }
            | Self::CoverageRepair { .. }
            | Self::WatchBudgetPatrol { .. } => true,
            Self::ChangedPaths { .. } | Self::ContentRefresh | Self::Shutdown => false,
        }
    }
}

/// 一件维护工作的结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum WorkOutcome {
    /// 成功的工作带回此后最早的正文补建时刻（按库里的欠账算），队列据此换闹钟。
    Succeeded {
        next_content_refresh: Option<Instant>,
    },
    Failed {
        message: String,
    },
    /// 被重启或关机打断，没有结论。
    Cancelled,
}

#[derive(Debug, Clone)]
pub(super) struct DirtyRootRecoveryState {
    ready_at: Instant,
    retry_attempts: u32,
    running: bool,
    dirtied_while_running: bool,
    /// 这个位置最近一次检查失败的原因；有它就说明索引对这个位置不完整，直到重查成功。
    failure: Option<String>,
}

#[derive(Debug)]
pub(super) struct PendingDaemonWork {
    roots: Vec<PathBuf>,
    startup_check_requested: bool,
    pub(super) changed_watch_paths: BoundedPathSet,
    coverage_repair_scopes: BoundedPathSet,
    watch_budget_patrol_directories: Option<Vec<PathBuf>>,
    pub(super) dirty_roots: BTreeMap<PathBuf, DirtyRootRecoveryState>,
    /// 最早一笔正文补建欠账的时刻。欠账本身在 SQLite 里，这里只是闹钟，每件工作成功时换新。
    content_refresh_at: Option<Instant>,
    shutdown_requested: bool,
}

impl PendingDaemonWork {
    pub(super) fn new(roots: Vec<PathBuf>) -> Self {
        Self {
            roots,
            startup_check_requested: false,
            changed_watch_paths: BoundedPathSet::new(
                MAX_PENDING_LOCAL_PATHS,
                MAX_PENDING_LOCAL_PATH_BYTES,
            ),
            coverage_repair_scopes: BoundedPathSet::new(
                MAX_PENDING_COVERAGE_SCOPES,
                MAX_PENDING_COVERAGE_SCOPE_BYTES,
            ),
            watch_budget_patrol_directories: None,
            dirty_roots: BTreeMap::new(),
            content_refresh_at: None,
            shutdown_requested: false,
        }
    }

    pub(super) fn absorb_request(&mut self, work_request: DaemonWorkRequest, now: Instant) {
        match work_request {
            DaemonWorkRequest::StartupCheck => self.startup_check_requested = true,
            DaemonWorkRequest::ChangedPaths { changed_paths } => {
                self.absorb_changed_paths(changed_paths, now)
            }
            DaemonWorkRequest::CoverageRepair { scopes } => {
                self.absorb_coverage_repairs(scopes, now)
            }
            DaemonWorkRequest::WatchBudgetPatrol { directories } => {
                debug_assert!(self.watch_budget_patrol_directories.is_none());
                self.watch_budget_patrol_directories = Some(directories);
            }
            DaemonWorkRequest::DirtyRootRecovery { roots } => self.request_dirty_roots(roots, now),
            DaemonWorkRequest::ContentRefresh => self.content_refresh_at = Some(now),
            DaemonWorkRequest::Shutdown => self.shutdown_requested = true,
        }
    }

    fn absorb_changed_paths(&mut self, paths: Vec<PathBuf>, now: Instant) {
        self.absorb_bounded_paths(paths, PendingPathClass::Changed, now);
    }

    fn absorb_coverage_repairs(&mut self, scopes: Vec<PathBuf>, now: Instant) {
        self.absorb_bounded_paths(scopes, PendingPathClass::CoverageRepair, now);
    }

    fn absorb_bounded_paths(
        &mut self,
        paths: Vec<PathBuf>,
        path_class: PendingPathClass,
        now: Instant,
    ) {
        for path in paths {
            let insertion = match path_class {
                PendingPathClass::Changed => self.changed_watch_paths.insert(path.clone()),
                PendingPathClass::CoverageRepair => {
                    self.coverage_repair_scopes.insert(path.clone())
                }
            };
            if insertion.is_ok() {
                continue;
            }
            let roots = self.containing_roots(&path);
            for root in &roots {
                self.changed_watch_paths
                    .retain(|pending| !pending.starts_with(root));
                self.coverage_repair_scopes
                    .retain(|pending| !pending.starts_with(root));
            }
            self.request_dirty_roots(roots, now);
        }
    }

    pub(super) fn request_dirty_roots(&mut self, roots: Vec<PathBuf>, now: Instant) {
        for root in roots {
            let Some(state) = self.dirty_roots.get_mut(&root) else {
                self.dirty_roots.insert(
                    root,
                    DirtyRootRecoveryState {
                        ready_at: now + DIRTY_ROOT_QUIET_WINDOW,
                        retry_attempts: 0,
                        running: false,
                        dirtied_while_running: false,
                        failure: None,
                    },
                );
                continue;
            };
            if state.running {
                state.dirtied_while_running = true;
            } else {
                state.ready_at = state.ready_at.max(now + DIRTY_ROOT_QUIET_WINDOW);
            }
        }
    }

    pub(super) fn take_next_work(&mut self, now: Instant) -> Option<DaemonWorkRequest> {
        if self.shutdown_requested {
            self.shutdown_requested = false;
            return Some(DaemonWorkRequest::Shutdown);
        }
        if self.startup_check_requested {
            self.startup_check_requested = false;
            return Some(DaemonWorkRequest::StartupCheck);
        }

        let changed_paths = self.changed_watch_paths.take_paths();
        if !changed_paths.is_empty() {
            return Some(DaemonWorkRequest::ChangedPaths { changed_paths });
        }

        let scopes = self.coverage_repair_scopes.take_paths();
        if !scopes.is_empty() {
            return Some(DaemonWorkRequest::CoverageRepair { scopes });
        }

        let ready_roots = self
            .dirty_roots
            .iter_mut()
            .filter_map(|(root, state)| {
                (!state.running && state.ready_at <= now).then(|| {
                    state.running = true;
                    state.dirtied_while_running = false;
                    root.clone()
                })
            })
            .collect::<Vec<_>>();
        if !ready_roots.is_empty() {
            return Some(DaemonWorkRequest::DirtyRootRecovery { roots: ready_roots });
        }

        if self.content_refresh_at.is_some_and(|due| due <= now) {
            self.content_refresh_at = None;
            return Some(DaemonWorkRequest::ContentRefresh);
        }

        self.watch_budget_patrol_directories
            .take()
            .map(|directories| DaemonWorkRequest::WatchBudgetPatrol { directories })
    }

    pub(super) fn finish_dirty_root_recovery(
        &mut self,
        roots: &[PathBuf],
        outcome: &WorkOutcome,
        now: Instant,
    ) {
        for root in roots {
            let Some(state) = self.dirty_roots.get_mut(root) else {
                continue;
            };
            state.running = false;
            match outcome {
                WorkOutcome::Succeeded { .. } if !state.dirtied_while_running => {
                    self.dirty_roots.remove(root);
                    continue;
                }
                WorkOutcome::Succeeded { .. } => state.failure = None,
                WorkOutcome::Failed { message } => state.failure = Some(message.clone()),
                WorkOutcome::Cancelled => continue,
            }
            state.retry_attempts = state.retry_attempts.saturating_add(1);
            state.ready_at = now + dirty_root_retry_delay(state.retry_attempts);
        }
    }

    /// 一件非重查的工作失败：它涉及的位置排进退避重查，并记下原因。
    pub(super) fn record_failed_roots(&mut self, roots: Vec<PathBuf>, message: &str, now: Instant) {
        for root in roots {
            let state = self
                .dirty_roots
                .entry(root)
                .or_insert(DirtyRootRecoveryState {
                    ready_at: now,
                    retry_attempts: 0,
                    running: false,
                    dirtied_while_running: false,
                    failure: None,
                });
            state.retry_attempts = state.retry_attempts.saturating_add(1);
            state.ready_at = now + dirty_root_retry_delay(state.retry_attempts);
            state.failure = Some(message.to_owned());
        }
    }

    /// 外部情况变了（挂载表变化）：失败待重查、又没在跑的位置不再等退避，立刻重查。
    pub(super) fn retry_failed_roots_now(&mut self, now: Instant) {
        for state in self.dirty_roots.values_mut() {
            if state.failure.is_some() && !state.running {
                state.ready_at = state.ready_at.min(now);
            }
        }
    }

    pub(super) fn index_completeness(&self) -> IndexCompleteness {
        match self
            .dirty_roots
            .values()
            .find_map(|state| state.failure.as_ref())
        {
            Some(message) => IndexCompleteness::Incomplete {
                message: message.clone(),
            },
            None => IndexCompleteness::Complete,
        }
    }

    fn roots_containing(&self, paths: &[PathBuf]) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        for path in paths {
            for root in self.containing_roots(path) {
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
        roots
    }

    pub(super) fn next_deadline(&self) -> Option<Instant> {
        self.dirty_roots
            .values()
            .filter(|state| !state.running)
            .map(|state| state.ready_at)
            .chain(self.content_refresh_at)
            .min()
    }

    fn containing_roots(&self, path: &Path) -> Vec<PathBuf> {
        let roots = self
            .roots
            .iter()
            .filter(|root| path.starts_with(root))
            .cloned()
            .collect::<Vec<_>>();
        if roots.is_empty() {
            self.roots.clone()
        } else {
            roots
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum PendingPathClass {
    Changed,
    CoverageRepair,
}

/// 30 秒起，每次翻倍，封顶 30 分钟（30 秒 × 2⁶ 已超过上限）。
pub(super) fn dirty_root_retry_delay(retry_attempts: u32) -> Duration {
    let multiplier = 1_u32 << retry_attempts.saturating_sub(1).min(6);
    DIRTY_ROOT_RETRY_BASE
        .saturating_mul(multiplier)
        .min(DIRTY_ROOT_RETRY_MAX)
}

/// worker 正在做的那件工作，结束时由 `finish_work` 交回，决定失败要记到哪些位置上。
#[derive(Debug)]
enum InFlightWork {
    FullCheck,
    Local { roots: Vec<PathBuf> },
    WatchBudgetPatrol { roots: Vec<PathBuf> },
    DirtyRootRecovery { roots: Vec<PathBuf> },
}

impl InFlightWork {
    fn of(work_request: &DaemonWorkRequest, pending_work: &PendingDaemonWork) -> Option<Self> {
        Some(match work_request {
            DaemonWorkRequest::StartupCheck => Self::FullCheck,
            DaemonWorkRequest::ChangedPaths {
                changed_paths: paths,
            }
            | DaemonWorkRequest::CoverageRepair { scopes: paths } => Self::Local {
                roots: pending_work.roots_containing(paths),
            },
            DaemonWorkRequest::WatchBudgetPatrol { directories } => Self::WatchBudgetPatrol {
                roots: pending_work.roots_containing(directories),
            },
            DaemonWorkRequest::DirtyRootRecovery { roots } => Self::DirtyRootRecovery {
                roots: roots.clone(),
            },
            // 到期路径要到 writer 里才取得出来，失败只能按全部位置重查。
            DaemonWorkRequest::ContentRefresh => Self::Local {
                roots: pending_work.roots.clone(),
            },
            DaemonWorkRequest::Shutdown => return None,
        })
    }
}

#[derive(Debug)]
struct DaemonWorkQueueState {
    accepting_new_work: bool,
    in_flight: Option<InFlightWork>,
    watch_budget_patrol_not_before: Option<Instant>,
    pending_work: PendingDaemonWork,
}

#[derive(Debug)]
pub(super) struct DaemonWorkQueue {
    state: Mutex<DaemonWorkQueueState>,
    ready_signal: Condvar,
}

impl DaemonWorkQueue {
    pub(super) fn new(roots: Vec<PathBuf>) -> Self {
        Self {
            state: Mutex::new(DaemonWorkQueueState {
                accepting_new_work: true,
                in_flight: None,
                watch_budget_patrol_not_before: None,
                pending_work: PendingDaemonWork::new(roots),
            }),
            ready_signal: Condvar::new(),
        }
    }

    /// 每轮维护的队列：全量检查排第一，新纳入的前沿目录紧随其后。
    pub(super) fn starting_with_full_check(
        roots: Vec<PathBuf>,
        newly_included_frontiers: Vec<PathBuf>,
    ) -> Self {
        let mut queue = Self::new(roots);
        let pending_work = &mut queue
            .state
            .get_mut()
            .expect("search daemon work queue mutex poisoned")
            .pending_work;
        let now = Instant::now();
        pending_work.absorb_request(DaemonWorkRequest::StartupCheck, now);
        if !newly_included_frontiers.is_empty() {
            pending_work.absorb_request(
                DaemonWorkRequest::ChangedPaths {
                    changed_paths: newly_included_frontiers,
                },
                now,
            );
        }
        queue
    }

    pub(super) fn enqueue(&self, work_request: DaemonWorkRequest) -> SearchResult<()> {
        let mut state = self
            .state
            .lock()
            .expect("search daemon work queue mutex poisoned");
        if !state.accepting_new_work {
            return Err(daemon_core_stopped());
        }
        state
            .pending_work
            .absorb_request(work_request, Instant::now());
        self.ready_signal.notify_one();
        Ok(())
    }

    pub(super) fn try_enqueue_watch_budget_patrol(
        &self,
        directories: &[PathBuf],
    ) -> SearchResult<bool> {
        self.try_enqueue_watch_budget_patrol_at(directories, Instant::now())
    }

    fn try_enqueue_watch_budget_patrol_at(
        &self,
        directories: &[PathBuf],
        now: Instant,
    ) -> SearchResult<bool> {
        let mut state = self
            .state
            .lock()
            .expect("search daemon work queue mutex poisoned");
        if !state.accepting_new_work {
            return Err(daemon_core_stopped());
        }
        let patrol_running = matches!(
            state.in_flight,
            Some(InFlightWork::WatchBudgetPatrol { .. })
        );
        if patrol_running
            || state.pending_work.watch_budget_patrol_directories.is_some()
            || state
                .watch_budget_patrol_not_before
                .is_some_and(|not_before| now < not_before)
        {
            return Ok(false);
        }
        state.pending_work.absorb_request(
            DaemonWorkRequest::WatchBudgetPatrol {
                directories: directories.to_vec(),
            },
            now,
        );
        self.ready_signal.notify_one();
        Ok(true)
    }

    pub(super) fn begin_shutdown(&self) {
        let mut state = self
            .state
            .lock()
            .expect("search daemon work queue mutex poisoned");
        state.accepting_new_work = false;
        state.pending_work.shutdown_requested = true;
        self.ready_signal.notify_one();
    }

    pub(super) fn retry_failed_roots_now(&self) {
        let mut state = self
            .state
            .lock()
            .expect("search daemon work queue mutex poisoned");
        state.pending_work.retry_failed_roots_now(Instant::now());
        self.ready_signal.notify_one();
    }

    /// 交回 `wait_for_next_work` 取走的那件工作的结论，返回此后索引的完整度。
    pub(super) fn finish_work(&self, outcome: &WorkOutcome) -> IndexCompleteness {
        self.finish_work_at(outcome, Instant::now())
    }

    fn finish_work_at(&self, outcome: &WorkOutcome, now: Instant) -> IndexCompleteness {
        let mut guard = self
            .state
            .lock()
            .expect("search daemon work queue mutex poisoned");
        let state = &mut *guard;
        let in_flight = state
            .in_flight
            .take()
            .expect("finished search daemon work was never taken");
        let failure = match outcome {
            WorkOutcome::Failed { message } => Some(message.as_str()),
            WorkOutcome::Succeeded { .. } | WorkOutcome::Cancelled => None,
        };
        if let WorkOutcome::Succeeded {
            next_content_refresh,
        } = outcome
        {
            state.pending_work.content_refresh_at = *next_content_refresh;
        }
        let pending_work = &mut state.pending_work;
        match in_flight {
            InFlightWork::FullCheck => {
                if let Some(message) = failure {
                    let roots = pending_work.roots.clone();
                    pending_work.record_failed_roots(roots, message, now);
                }
            }
            InFlightWork::Local { roots } => {
                if let Some(message) = failure {
                    pending_work.record_failed_roots(roots, message, now);
                }
            }
            InFlightWork::WatchBudgetPatrol { roots } => {
                if let Some(message) = failure {
                    pending_work.record_failed_roots(roots, message, now);
                }
                state.watch_budget_patrol_not_before = Some(now + WATCH_BUDGET_PATROL_INTERVAL);
            }
            InFlightWork::DirtyRootRecovery { roots } => {
                pending_work.finish_dirty_root_recovery(&roots, outcome, now);
            }
        }
        self.ready_signal.notify_one();
        state.pending_work.index_completeness()
    }

    pub(super) fn wait_for_next_work(&self) -> DaemonWorkRequest {
        let mut state = self
            .state
            .lock()
            .expect("search daemon work queue mutex poisoned");
        loop {
            if let Some(work_request) = state.pending_work.take_next_work(Instant::now()) {
                state.in_flight = InFlightWork::of(&work_request, &state.pending_work);
                return work_request;
            }
            match state.pending_work.next_deadline() {
                Some(deadline) => {
                    let wait = deadline.saturating_duration_since(Instant::now());
                    let (next_state, _) = self
                        .ready_signal
                        .wait_timeout(state, wait)
                        .expect("search daemon work queue mutex poisoned");
                    state = next_state;
                }
                None => {
                    state = self
                        .ready_signal
                        .wait(state)
                        .expect("search daemon work queue mutex poisoned");
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "work_queue_tests.rs"]
mod tests;
