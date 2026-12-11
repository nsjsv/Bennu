use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{
    self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, TrySendError,
};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::{SearchError, SearchResult};
use crate::SearchIndexConfig;

use super::bounded_paths::estimated_path_bytes;
use super::busy_directories::BusyDirectories;
use super::inotify_watch::WatchEvent;
use super::memory::release_allocator_idle_pages;
use super::pending_watch_paths::{PathChange, PendingWatchPaths};
use super::watch_coverage::{RecommendedWatchCoverage, WatchCoverageRefresh};
use super::work_queue::WATCH_BUDGET_PATROL_INTERVAL;
use super::{DaemonLifecycleSnapshot, DaemonWorkQueue, DaemonWorkRequest};

/// 事件源源不断时，一轮最多排干这么久就去交到期路径。
const EVENT_DRAIN_SLICE: Duration = Duration::from_millis(250);
const WATCH_COVERAGE_RETRY_INTERVAL: Duration = Duration::from_secs(30);
const WATCH_EVENT_CHANNEL_CAPACITY: usize = 32;
const MAX_EVENT_PATH_BYTES: usize = 65_536;
const MAX_PENDING_WATCH_PATHS: usize = 2_048;
const MAX_PENDING_WATCH_PATH_BYTES: usize = 1_048_576;

/// 接入线程收的消息。它没有定时器，平时一直等着：空闲的服务不该自己醒来。
pub(super) enum IngressMessage {
    Watch(WatchEvent),
    /// 它要看的共享状态变了（溢出的根目录、按快照补监听的请求），或要它停下。
    Wake,
}

fn wake_ingress(sender: &SyncSender<IngressMessage>) {
    // 通道满着说明接入线程本来就要醒来排干，不用再塞。
    let _ = sender.try_send(IngressMessage::Wake);
}

/// 接入线程的消息通道，在维护线程之前建好：维护线程要拿它请求补监听。
pub(super) struct IngressChannel {
    sender: SyncSender<IngressMessage>,
    receiver: Receiver<IngressMessage>,
    snapshot_restore_requested: Arc<AtomicBool>,
}

impl IngressChannel {
    pub(super) fn new() -> Self {
        let (sender, receiver) = mpsc::sync_channel(WATCH_EVENT_CHANNEL_CAPACITY);
        Self {
            sender,
            receiver,
            snapshot_restore_requested: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(super) fn snapshot_restore_request(&self) -> SnapshotRestoreRequest {
        SnapshotRestoreRequest {
            requested: Arc::clone(&self.snapshot_restore_requested),
            wake: self.sender.clone(),
        }
    }
}

/// 维护工作找到了没经过监听事件的目录（启动核对、溢出重查……），请接入线程按快照补监听。
#[derive(Clone)]
pub(super) struct SnapshotRestoreRequest {
    requested: Arc<AtomicBool>,
    wake: SyncSender<IngressMessage>,
}

impl SnapshotRestoreRequest {
    pub(super) fn request(&self) {
        self.requested.store(true, Ordering::Release);
        wake_ingress(&self.wake);
    }
}

pub(super) struct WatchOverflowState {
    roots: Vec<PathBuf>,
    epoch: AtomicU64,
    all_roots_dirty: AtomicBool,
    dirty_roots: Mutex<BTreeSet<PathBuf>>,
}

impl WatchOverflowState {
    pub(super) fn new(roots: Vec<PathBuf>) -> Self {
        Self {
            roots,
            epoch: AtomicU64::new(0),
            all_roots_dirty: AtomicBool::new(false),
            dirty_roots: Mutex::new(BTreeSet::new()),
        }
    }

    fn record_paths(&self, paths: &[PathBuf]) {
        if paths.is_empty() {
            self.record_all_roots();
            return;
        }
        let Ok(mut dirty_roots) = self.dirty_roots.try_lock() else {
            self.record_all_roots();
            return;
        };
        for path in paths {
            let Some(root) = self
                .roots
                .iter()
                .filter(|root| path == root.as_path() || path.starts_with(root))
                .max_by_key(|root| root.components().count())
            else {
                self.all_roots_dirty.store(true, Ordering::Release);
                continue;
            };
            dirty_roots.insert(root.clone());
        }
        self.advance_epoch();
    }

    fn record_all_roots(&self) {
        self.all_roots_dirty.store(true, Ordering::Release);
        self.advance_epoch();
    }

    fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    fn take_dirty_roots(&self) -> Vec<PathBuf> {
        if self.all_roots_dirty.swap(false, Ordering::AcqRel) {
            if let Ok(mut dirty_roots) = self.dirty_roots.lock() {
                dirty_roots.clear();
            }
            return self.roots.clone();
        }
        self.dirty_roots
            .lock()
            .expect("watch overflow roots mutex poisoned")
            .split_off(&PathBuf::new())
            .into_iter()
            .collect()
    }

    fn advance_epoch(&self) {
        let _ = self
            .epoch
            .try_update(Ordering::AcqRel, Ordering::Acquire, |epoch| {
                Some(epoch.saturating_add(1))
            });
    }
}

pub(super) struct DaemonWatchIngressBootstrap {
    coverage: RecommendedWatchCoverage,
    channel: IngressChannel,
    overflow_state: Arc<WatchOverflowState>,
    initial_refresh: WatchCoverageRefresh,
}

pub(super) struct DaemonWatchIngress {
    stop_sender: Sender<()>,
    wake: SyncSender<IngressMessage>,
    dispatch_thread: thread::JoinHandle<()>,
}

struct WatchBudgetPatrolSchedule {
    next_submission: Instant,
    deferred_directories: Option<Vec<PathBuf>>,
}

impl WatchBudgetPatrolSchedule {
    fn new(now: Instant) -> Self {
        Self {
            next_submission: now + WATCH_BUDGET_PATROL_INTERVAL,
            deferred_directories: None,
        }
    }

    fn submit_due(
        &mut self,
        coverage: &mut RecommendedWatchCoverage,
        work_queue: &DaemonWorkQueue,
        now: Instant,
    ) -> SearchResult<()> {
        if self.deferred_directories.is_none() && now < self.next_submission {
            return Ok(());
        }
        if self.deferred_directories.is_none() {
            let directories = coverage.next_watch_budget_patrol()?;
            if directories.is_empty() {
                self.next_submission = now + WATCH_BUDGET_PATROL_INTERVAL;
                return Ok(());
            }
            self.deferred_directories = Some(directories);
        }

        let directories = self
            .deferred_directories
            .as_deref()
            .expect("watch budget patrol directories missing");
        if work_queue.try_enqueue_watch_budget_patrol(directories)? {
            self.deferred_directories = None;
        }
        // 上一批还没做完时这一批留着，隔一个间隔再试。
        self.next_submission = now + WATCH_BUDGET_PATROL_INTERVAL;
        Ok(())
    }

    /// 只有超出监听预算、要巡检时才定时醒来。
    fn next_wake(&self, coverage: &RecommendedWatchCoverage) -> Option<Instant> {
        (self.deferred_directories.is_some() || coverage.needs_budget_patrol())
            .then_some(self.next_submission)
    }
}

impl DaemonWatchIngressBootstrap {
    pub(super) fn establish(
        config: SearchIndexConfig,
        database_path: PathBuf,
        channel: IngressChannel,
    ) -> SearchResult<Self> {
        let overflow_state = Arc::new(WatchOverflowState::new(
            config.available_roots().cloned().collect(),
        ));
        let mut coverage = RecommendedWatchCoverage::create(
            config,
            database_path,
            channel.sender.clone(),
            Arc::clone(&overflow_state),
        )?;
        let initial_refresh = coverage.initialize()?;
        release_allocator_idle_pages();

        Ok(Self {
            coverage,
            channel,
            overflow_state,
            initial_refresh,
        })
    }

    pub(super) fn spawn(
        self,
        work_queue: Arc<DaemonWorkQueue>,
        lifecycle_snapshot: Arc<Mutex<DaemonLifecycleSnapshot>>,
        busy_directories: Arc<Mutex<BusyDirectories>>,
    ) -> SearchResult<DaemonWatchIngress> {
        let (stop_sender, stop_receiver) = mpsc::channel();
        let Self {
            coverage,
            channel,
            overflow_state,
            initial_refresh,
        } = self;
        let wake = channel.sender.clone();
        let dispatch_thread = thread::Builder::new()
            .name("file-search-watch-ingress".to_owned())
            .spawn(move || {
                WatchIngressLoop {
                    coverage,
                    initial_refresh,
                    message_receiver: channel.receiver,
                    overflow_state,
                    snapshot_restore_requested: channel.snapshot_restore_requested,
                    stop_receiver,
                    work_queue,
                    lifecycle_snapshot,
                    busy_directories,
                }
                .run()
            })
            .map_err(|error| {
                SearchError::WorkerFailed(format!("could not spawn watch ingress: {error}"))
            })?;

        Ok(DaemonWatchIngress {
            stop_sender,
            wake,
            dispatch_thread,
        })
    }
}

impl DaemonWatchIngress {
    pub(super) fn shutdown(self) {
        let _ = self.stop_sender.send(());
        wake_ingress(&self.wake);
        let _ = self.dispatch_thread.join();
    }
}

struct WatchIngressLoop {
    coverage: RecommendedWatchCoverage,
    initial_refresh: WatchCoverageRefresh,
    message_receiver: Receiver<IngressMessage>,
    overflow_state: Arc<WatchOverflowState>,
    snapshot_restore_requested: Arc<AtomicBool>,
    stop_receiver: Receiver<()>,
    work_queue: Arc<DaemonWorkQueue>,
    lifecycle_snapshot: Arc<Mutex<DaemonLifecycleSnapshot>>,
    busy_directories: Arc<Mutex<BusyDirectories>>,
}

impl WatchIngressLoop {
    fn run(self) {
        let Self {
            mut coverage,
            initial_refresh,
            message_receiver,
            overflow_state,
            snapshot_restore_requested,
            stop_receiver,
            work_queue,
            lifecycle_snapshot,
            busy_directories,
        } = self;
        if publish_watch_coverage_refresh(
            &work_queue,
            &lifecycle_snapshot,
            &busy_directories,
            Vec::new(),
            initial_refresh,
        )
        .is_err()
        {
            return;
        }
        let mut next_coverage_retry = Instant::now() + WATCH_COVERAGE_RETRY_INTERVAL;
        let mut budget_patrol_schedule = WatchBudgetPatrolSchedule::new(Instant::now());
        let mut observed_overflow_epoch = overflow_state.epoch();
        let mut pending_paths =
            PendingWatchPaths::new(MAX_PENDING_WATCH_PATHS, MAX_PENDING_WATCH_PATH_BYTES);

        loop {
            if ingress_should_stop(&stop_receiver) {
                break;
            }
            if let Err(error) =
                budget_patrol_schedule.submit_due(&mut coverage, &work_queue, Instant::now())
            {
                coverage.mark_backend_unavailable(error.to_string());
                record_watch_channel_failure(&mut coverage, &lifecycle_snapshot);
                break;
            }

            if snapshot_restore_requested.swap(false, Ordering::AcqRel) {
                match coverage.restore_snapshot_directories() {
                    Ok(refresh) => {
                        release_allocator_idle_pages();
                        if publish_watch_coverage_refresh(
                            &work_queue,
                            &lifecycle_snapshot,
                            &busy_directories,
                            Vec::new(),
                            refresh,
                        )
                        .is_err()
                        {
                            break;
                        }
                    }
                    Err(error) => {
                        coverage.mark_backend_unavailable(error.to_string());
                        record_watch_channel_failure(&mut coverage, &lifecycle_snapshot);
                    }
                }
            }

            let current_overflow_epoch = overflow_state.epoch();
            if current_overflow_epoch != observed_overflow_epoch {
                observed_overflow_epoch = current_overflow_epoch;
                let dirty_roots = overflow_state.take_dirty_roots();
                pending_paths.forget_under(&dirty_roots);
                if !dirty_roots.is_empty()
                    && work_queue
                        .enqueue(DaemonWorkRequest::DirtyRootRecovery { roots: dirty_roots })
                        .is_err()
                {
                    break;
                }
                continue;
            }

            // 只等真有的期限：到期路径、监听缺口重试、超预算巡检；都没有就一直等消息。
            let wake_at = [
                pending_paths.next_due(),
                coverage.has_gaps().then_some(next_coverage_retry),
                budget_patrol_schedule.next_wake(&coverage),
            ]
            .into_iter()
            .flatten()
            .min();
            let mut next_message = match wake_at {
                Some(wake_at) => {
                    message_receiver.recv_timeout(wake_at.saturating_duration_since(Instant::now()))
                }
                None => message_receiver
                    .recv()
                    .map_err(|_| RecvTimeoutError::Disconnected),
            };
            let drain_deadline = Instant::now() + EVENT_DRAIN_SLICE;
            loop {
                let event = match next_message {
                    Ok(IngressMessage::Watch(event)) => event,
                    Ok(IngressMessage::Wake) | Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => {
                        record_watch_channel_failure(&mut coverage, &lifecycle_snapshot);
                        return;
                    }
                };
                let (path, change) = match event {
                    WatchEvent::Changed(path) => (path, PathChange::Written),
                    WatchEvent::Removed(path) => (path, PathChange::Removed),
                    WatchEvent::QueueOverflow => {
                        overflow_state.record_paths(&[]);
                        break;
                    }
                    WatchEvent::Failed(message) => {
                        handle_watch_failure(
                            &mut coverage,
                            message,
                            &overflow_state,
                            &lifecycle_snapshot,
                        );
                        break;
                    }
                };
                if let Err(path) = pending_paths.record(path, change, Instant::now()) {
                    let flushed = pending_paths.take_all(Instant::now());
                    let refresh = coverage.refresh_changed_paths(&flushed);
                    if publish_watch_coverage_refresh(
                        &work_queue,
                        &lifecycle_snapshot,
                        &busy_directories,
                        flushed,
                        refresh,
                    )
                    .is_err()
                    {
                        return;
                    }
                    pending_paths
                        .record(path, change, Instant::now())
                        .expect("an emptied pending path queue takes one event path");
                }
                if Instant::now() >= drain_deadline {
                    break;
                }
                next_message = message_receiver.try_recv().map_err(|error| match error {
                    TryRecvError::Empty => RecvTimeoutError::Timeout,
                    TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                });
            }

            // 溢出的根目录整个重查，下一轮开头处理；它们下面等着的路径不必再交。
            if overflow_state.epoch() != observed_overflow_epoch {
                continue;
            }

            let due_paths = pending_paths.take_due(Instant::now());
            if !due_paths.is_empty() {
                let refresh = coverage.refresh_changed_paths(&due_paths);
                if publish_watch_coverage_refresh(
                    &work_queue,
                    &lifecycle_snapshot,
                    &busy_directories,
                    due_paths,
                    refresh,
                )
                .is_err()
                {
                    break;
                }
            }

            if Instant::now() >= next_coverage_retry {
                if publish_watch_coverage_refresh(
                    &work_queue,
                    &lifecycle_snapshot,
                    &busy_directories,
                    Vec::new(),
                    coverage.retry_gaps(),
                )
                .is_err()
                {
                    break;
                }
                next_coverage_retry = Instant::now() + WATCH_COVERAGE_RETRY_INTERVAL;
            }
        }
    }
}

/// 读事件失败：之后的变化都收不到了，所有根目录记脏，后端标为不可用。
fn handle_watch_failure(
    coverage: &mut RecommendedWatchCoverage,
    message: String,
    overflow_state: &WatchOverflowState,
    lifecycle_snapshot: &Mutex<DaemonLifecycleSnapshot>,
) {
    overflow_state.record_paths(&[]);
    tracing::warn!(
        target: "file_search::watch",
        event = "watch_ingress_error",
        error = %crate::logging::bounded_search_log_detail(&message),
        "filesystem watch ingress degraded"
    );
    coverage.mark_backend_unavailable(message);
    lifecycle_snapshot
        .lock()
        .expect("search daemon lifecycle mutex poisoned")
        .update_watch_coverage(coverage.health());
}

/// 监听到的变化交给维护的唯一出口（到期的、装不下提前交的都经过这里）：变化次数在这里按文件夹
/// 记；补监听的 `repair_paths` 不是变化，不记。
fn publish_watch_coverage_refresh(
    work_queue: &DaemonWorkQueue,
    lifecycle_snapshot: &Mutex<DaemonLifecycleSnapshot>,
    busy_directories: &Mutex<BusyDirectories>,
    changed_paths: Vec<PathBuf>,
    refresh: WatchCoverageRefresh,
) -> SearchResult<()> {
    if !changed_paths.is_empty() {
        busy_directories
            .lock()
            .expect("search busy directories mutex poisoned")
            .record(&changed_paths);
    }
    let mut local_paths = changed_paths;
    local_paths.extend(refresh.repair_paths);
    if !local_paths.is_empty() {
        work_queue.enqueue(DaemonWorkRequest::ChangedPaths {
            changed_paths: local_paths,
        })?;
    }
    if !refresh.patrol_paths.is_empty() {
        work_queue.enqueue(DaemonWorkRequest::CoverageRepair {
            scopes: refresh.patrol_paths,
        })?;
    }

    lifecycle_snapshot
        .lock()
        .expect("search daemon lifecycle mutex poisoned")
        .update_watch_coverage(refresh.health);
    Ok(())
}

fn record_watch_channel_failure(
    coverage: &mut RecommendedWatchCoverage,
    lifecycle_snapshot: &Mutex<DaemonLifecycleSnapshot>,
) {
    coverage.mark_backend_unavailable("watch event channel disconnected");
    lifecycle_snapshot
        .lock()
        .expect("search daemon lifecycle mutex poisoned")
        .update_watch_coverage(coverage.health());
}

fn ingress_should_stop(stop_receiver: &Receiver<()>) -> bool {
    matches!(
        stop_receiver.try_recv(),
        Ok(()) | Err(TryRecvError::Disconnected)
    )
}

/// 读事件线程把变化交给接入线程。通道满或路径过长时不阻塞读线程，改记所属根目录脏，
/// 由脏根恢复补上；内核队列溢出时所有根目录都脏。记了脏要叫醒接入线程，它不会自己醒来看。
pub(super) fn deliver_watch_event(
    event_sender: &SyncSender<IngressMessage>,
    overflow_state: &WatchOverflowState,
    event: WatchEvent,
) {
    let path = match &event {
        WatchEvent::Changed(path) | WatchEvent::Removed(path) => {
            if estimated_path_bytes(path) > MAX_EVENT_PATH_BYTES {
                overflow_state.record_paths(std::slice::from_ref(path));
                wake_ingress(event_sender);
                return;
            }
            Some(path.clone())
        }
        WatchEvent::QueueOverflow => {
            overflow_state.record_paths(&[]);
            wake_ingress(event_sender);
            return;
        }
        WatchEvent::Failed(_) => None,
    };
    match event_sender.try_send(IngressMessage::Watch(event)) {
        Ok(()) | Err(TrySendError::Disconnected(_)) => {}
        Err(TrySendError::Full(_)) => {
            overflow_state.record_paths(path.as_slice());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_tracks_only_the_affected_root() {
        let first = PathBuf::from("/first");
        let second = PathBuf::from("/second");
        let state = WatchOverflowState::new(vec![first.clone(), second]);

        state.record_paths(&[first.join("changed.txt")]);

        assert_eq!(state.take_dirty_roots(), vec![first]);
    }
}
