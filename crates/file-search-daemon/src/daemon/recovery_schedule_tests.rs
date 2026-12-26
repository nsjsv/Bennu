//! 变化太多记不下时什么时候补扫、失败了隔多久再试、闲着时什么都不做。

use super::*;

#[test]
fn ordinary_paths_arriving_during_startup_stay_local() {
    let root = PathBuf::from("/root");
    let changed = root.join("changed.txt");
    let now = Instant::now();
    let mut pending = PendingDaemonWork::new(vec![root]);
    pending.absorb_request(DaemonWorkRequest::StartupCheck, now);
    pending.absorb_request(
        DaemonWorkRequest::ChangedPaths {
            changed_paths: vec![changed.clone()],
        },
        now,
    );

    assert_eq!(
        pending.take_next_work(now),
        Some(DaemonWorkRequest::StartupCheck)
    );
    assert_eq!(
        pending.take_next_work(now),
        Some(DaemonWorkRequest::ChangedPaths {
            changed_paths: vec![changed],
        })
    );
    assert!(pending.dirty_roots.is_empty());
}

#[test]
fn pending_path_overflow_marks_one_root_dirty_after_the_quiet_window() {
    let first_root = PathBuf::from("/first");
    let second_root = PathBuf::from("/second");
    let now = Instant::now();
    let mut pending = PendingDaemonWork::new(vec![first_root.clone(), second_root]);
    pending.changed_watch_paths = BoundedPathSet::new(1, usize::MAX);
    pending.absorb_request(
        DaemonWorkRequest::ChangedPaths {
            changed_paths: vec![first_root.join("one"), first_root.join("two")],
        },
        now,
    );

    assert!(pending.take_next_work(now).is_none());
    assert_eq!(
        pending.take_next_work(now + DIRTY_ROOT_QUIET_WINDOW),
        Some(DaemonWorkRequest::DirtyRootRecovery {
            roots: vec![first_root],
        })
    );
}

#[test]
fn repeated_overflow_while_recovering_keeps_one_follow_up() {
    let root = PathBuf::from("/root");
    let now = Instant::now();
    let mut pending = PendingDaemonWork::new(vec![root.clone()]);
    pending.request_dirty_roots(vec![root.clone()], now);
    assert!(matches!(
        pending.take_next_work(now + DIRTY_ROOT_QUIET_WINDOW),
        Some(DaemonWorkRequest::DirtyRootRecovery { .. })
    ));

    pending.request_dirty_roots(vec![root.clone()], now + DIRTY_ROOT_QUIET_WINDOW);
    let first_finished_at = now + DIRTY_ROOT_QUIET_WINDOW;
    pending.finish_dirty_root_recovery(
        std::slice::from_ref(&root),
        &WorkOutcome::Succeeded {
            next_content_refresh: None,
        },
        first_finished_at,
    );

    assert!(pending
        .take_next_work(first_finished_at + DIRTY_ROOT_RETRY_BASE - Duration::from_millis(1))
        .is_none());
    assert_eq!(
        pending.take_next_work(first_finished_at + DIRTY_ROOT_RETRY_BASE),
        Some(DaemonWorkRequest::DirtyRootRecovery { roots: vec![root] })
    );
}

#[test]
fn new_overflow_does_not_shorten_an_existing_recovery_backoff() {
    let root = PathBuf::from("/root");
    let now = Instant::now();
    let mut pending = PendingDaemonWork::new(vec![root.clone()]);
    pending.request_dirty_roots(vec![root.clone()], now);
    let first_started_at = now + DIRTY_ROOT_QUIET_WINDOW;
    assert!(matches!(
        pending.take_next_work(first_started_at),
        Some(DaemonWorkRequest::DirtyRootRecovery { .. })
    ));
    pending.request_dirty_roots(vec![root.clone()], first_started_at);
    pending.finish_dirty_root_recovery(
        std::slice::from_ref(&root),
        &WorkOutcome::Succeeded {
            next_content_refresh: None,
        },
        first_started_at,
    );

    pending.request_dirty_roots(
        vec![root.clone()],
        first_started_at + Duration::from_secs(1),
    );

    assert!(pending
        .take_next_work(first_started_at + DIRTY_ROOT_QUIET_WINDOW)
        .is_none());
    assert!(matches!(
        pending.take_next_work(first_started_at + DIRTY_ROOT_RETRY_BASE),
        Some(DaemonWorkRequest::DirtyRootRecovery { roots }) if roots == vec![root]
    ));
}

#[test]
fn failed_dirty_recovery_uses_capped_backoff() {
    assert_eq!(dirty_root_retry_delay(1), Duration::from_secs(30));
    assert_eq!(dirty_root_retry_delay(2), Duration::from_secs(60));
    assert_eq!(dirty_root_retry_delay(6), Duration::from_secs(16 * 60));
    assert_eq!(dirty_root_retry_delay(7), Duration::from_secs(30 * 60));
    assert_eq!(dirty_root_retry_delay(100), DIRTY_ROOT_RETRY_MAX);
    assert_eq!(DIRTY_ROOT_RETRY_MAX, Duration::from_secs(30 * 60));
}

#[test]
fn healthy_idle_queue_has_no_periodic_work_even_after_twenty_four_hours() {
    let now = Instant::now();
    let mut pending = PendingDaemonWork::new(vec![PathBuf::from("/root")]);

    assert!(pending
        .take_next_work(now + Duration::from_secs(24 * 60 * 60))
        .is_none());
    assert!(pending.next_deadline().is_none());
}

#[test]
fn watch_budget_patrol_queue_allows_only_one_pending_or_running_batch() {
    let root = PathBuf::from("/root");
    let first = root.join("first");
    let second = root.join("second");
    let queue = DaemonWorkQueue::new(vec![root]);

    assert!(queue
        .try_enqueue_watch_budget_patrol(std::slice::from_ref(&first))
        .unwrap());
    assert!(!queue
        .try_enqueue_watch_budget_patrol(std::slice::from_ref(&second))
        .unwrap());
    assert_eq!(
        queue.wait_for_next_work(),
        DaemonWorkRequest::WatchBudgetPatrol {
            directories: vec![first]
        }
    );
    assert!(!queue
        .try_enqueue_watch_budget_patrol(std::slice::from_ref(&second))
        .unwrap());

    queue.finish_work(&WorkOutcome::Succeeded {
        next_content_refresh: None,
    });

    assert!(!queue
        .try_enqueue_watch_budget_patrol(std::slice::from_ref(&second))
        .unwrap());
}
