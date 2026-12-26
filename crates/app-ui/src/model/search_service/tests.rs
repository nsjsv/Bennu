use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use file_search::{
    IndexedQueryAvailability, SearchPathPreferences, SearchServicePhase, SearchServiceStatus,
    VersionedSearchPathPreferences,
};

use super::*;

fn healthy_status() -> SearchServiceStatus {
    SearchServiceStatus {
        phase: SearchServicePhase::Ready,
        query_availability: IndexedQueryAvailability::Available,
        index_status: None,
    }
}

fn timeout_diagnostic() -> SearchServiceDiagnostic {
    SearchServiceDiagnostic::new(
        SearchServiceDiagnosticKind::EndpointTimedOut,
        "endpoint timed out",
    )
}

#[test]
fn path_configuration_ignores_older_read_snapshots() {
    let mut state = SearchPathSettingsState::new();
    let current = VersionedSearchPathPreferences {
        revision: 7,
        preferences: SearchPathPreferences {
            custom_roots: vec![PathBuf::from("/mnt/current")],
            exclusions: Vec::new(),
            ..Default::default()
        },
    };
    state.accept_snapshot(current.clone());

    assert!(state
        .accept_snapshot(VersionedSearchPathPreferences {
            revision: 6,
            preferences: SearchPathPreferences::default(),
        })
        .is_none());
    assert_eq!(state.confirmed.as_ref(), Some(&current));
    assert_eq!(state.draft, current.preferences);
}

#[test]
fn path_configuration_stale_read_preserves_the_active_retry() {
    let mut state = SearchPathSettingsState::new();
    let current = VersionedSearchPathPreferences {
        revision: 7,
        preferences: SearchPathPreferences::default(),
    };
    state.accept_snapshot(current.clone());
    state.accept_apply_failure("transition failed".to_owned());
    assert!(state.request_retry_after_refresh());

    assert!(state
        .accept_snapshot(VersionedSearchPathPreferences {
            revision: 6,
            preferences: SearchPathPreferences::default(),
        })
        .is_none());

    assert_eq!(state.confirmed.as_ref(), Some(&current));
    assert!(!state.request_retry_after_refresh());
    let retry = state
        .accept_snapshot(current)
        .expect("the retry response must still replay the failed configuration");
    assert_eq!(retry.expected_revision, 7);
    assert_eq!(retry.preferences, SearchPathPreferences::default());
}

#[test]
fn path_configuration_stale_apply_rebases_pending_on_the_newer_snapshot() {
    let mut state = SearchPathSettingsState::new();
    state.accept_snapshot(VersionedSearchPathPreferences {
        revision: 4,
        preferences: SearchPathPreferences::default(),
    });
    let first = SearchPathPreferences {
        custom_roots: vec![PathBuf::from("/mnt/first")],
        exclusions: Vec::new(),
        ..Default::default()
    };
    let pending = SearchPathPreferences {
        custom_roots: vec![PathBuf::from("/mnt/pending")],
        exclusions: Vec::new(),
        ..Default::default()
    };
    let newer = VersionedSearchPathPreferences {
        revision: 6,
        preferences: SearchPathPreferences {
            custom_roots: vec![PathBuf::from("/mnt/peer")],
            exclusions: Vec::new(),
            ..Default::default()
        },
    };
    state.queue(first.clone()).unwrap();
    assert!(state.queue(pending.clone()).is_none());
    assert!(state.accept_snapshot(newer.clone()).is_none());

    let follow_up = state
        .accept_applied(VersionedSearchPathPreferences {
            revision: 5,
            preferences: first,
        })
        .expect("pending draft must rebase on the newer snapshot");

    assert_eq!(state.confirmed.as_ref(), Some(&newer));
    assert_eq!(follow_up.expected_revision, 6);
    assert_eq!(follow_up.preferences, pending);
}

#[test]
fn path_configuration_coalesces_to_one_follow_up_write() {
    let mut state = SearchPathSettingsState::new();
    state.accept_snapshot(VersionedSearchPathPreferences {
        revision: 4,
        preferences: SearchPathPreferences::default(),
    });
    let first_preferences = SearchPathPreferences {
        custom_roots: vec![PathBuf::from("/media/first")],
        exclusions: Vec::new(),
        ..Default::default()
    };
    let second_preferences = SearchPathPreferences {
        custom_roots: vec![PathBuf::from("/media/second")],
        exclusions: vec![PathBuf::from("/media/second/private")],
        ..Default::default()
    };

    let first = state
        .queue(first_preferences.clone())
        .expect("first write must start");
    assert_eq!(first.expected_revision, 4);
    assert!(state.queue(second_preferences.clone()).is_none());
    let follow_up = state
        .accept_applied(VersionedSearchPathPreferences {
            revision: 5,
            preferences: first_preferences,
        })
        .expect("latest pending snapshot must follow the first write");

    assert_eq!(follow_up.expected_revision, 5);
    assert_eq!(follow_up.preferences, second_preferences);
    assert!(state.apply_in_flight);
}

#[test]
fn path_configuration_failure_rebases_pending_draft_before_retry() {
    let mut state = SearchPathSettingsState::new();
    state.accept_snapshot(VersionedSearchPathPreferences {
        revision: 2,
        preferences: SearchPathPreferences::default(),
    });
    let draft = SearchPathPreferences {
        custom_roots: vec![PathBuf::from("/mnt/archive")],
        exclusions: Vec::new(),
        ..Default::default()
    };
    state.queue(draft.clone()).unwrap();
    state.accept_apply_failure("stale revision".to_owned());

    let retry = state
        .accept_snapshot(VersionedSearchPathPreferences {
            revision: 9,
            preferences: SearchPathPreferences {
                custom_roots: vec![PathBuf::from("/mnt/peer")],
                exclusions: Vec::new(),
                ..Default::default()
            },
        })
        .expect("fresh snapshot must rebase the pending draft");

    assert_eq!(retry.expected_revision, 9);
    assert_eq!(retry.preferences, draft);
    assert!(state.failure.is_none());
}

#[test]
fn path_configuration_retry_replays_the_failed_desired_revision() {
    let mut state = SearchPathSettingsState::new();
    let desired = SearchPathPreferences {
        custom_roots: vec![PathBuf::from("/mnt/archive")],
        exclusions: Vec::new(),
        ..Default::default()
    };
    state.accept_snapshot(VersionedSearchPathPreferences {
        revision: 2,
        preferences: SearchPathPreferences::default(),
    });
    state.queue(desired.clone()).unwrap();
    state.accept_apply_failure("transition failed".to_owned());

    assert!(state.request_retry_after_refresh());
    let retry = state
        .accept_snapshot(VersionedSearchPathPreferences {
            revision: 3,
            preferences: desired.clone(),
        })
        .expect("explicit retry must replay the desired snapshot");

    assert_eq!(retry.expected_revision, 3);
    assert_eq!(retry.preferences, desired);
    assert!(state.apply_in_flight);
}

#[test]
fn status_refresh_is_single_flight_and_rejects_late_outcomes() {
    let mut state = SearchServiceState::new();
    let first_request = state.begin_initial_status_request();

    assert!(state.request_status_refresh().is_none());
    assert!(state.accept_status_request_at(first_request, Ok(healthy_status()), UNIX_EPOCH,));
    let second_request = state.request_status_refresh().unwrap();
    assert!(!state.accept_status_request_at(
        first_request,
        Err(timeout_diagnostic()),
        UNIX_EPOCH + Duration::from_secs(1),
    ));
    assert!(state.accept_status_request_at(
        second_request,
        Ok(healthy_status()),
        UNIX_EPOCH + Duration::from_secs(2),
    ));
}

#[test]
fn one_timeout_preserves_the_confirmed_snapshot() {
    let mut state = SearchServiceState::new();
    let initial_request = state.begin_initial_status_request();
    state.accept_status_request_at(initial_request, Ok(healthy_status()), UNIX_EPOCH);
    let refresh_request = state.request_status_refresh().unwrap();

    state.accept_status_request_at(
        refresh_request,
        Err(timeout_diagnostic()),
        UNIX_EPOCH + Duration::from_secs(1),
    );

    assert_eq!(state.confirmed_status, Some(healthy_status()));
    assert!(matches!(
        state.endpoint,
        SearchEndpointState::Rechecking {
            consecutive_failures: 1,
            ..
        }
    ));
}

#[test]
fn temporary_failure_requires_three_consecutive_observations() {
    let mut state = SearchServiceState::new();

    for failure_index in 0..3 {
        let request = if failure_index == 0 {
            state.begin_initial_status_request()
        } else {
            state.request_status_refresh().unwrap()
        };
        state.accept_status_request_at(
            request,
            Err(timeout_diagnostic()),
            UNIX_EPOCH + Duration::from_secs(failure_index),
        );
    }

    assert!(matches!(
        state.endpoint,
        SearchEndpointState::Unavailable { .. }
    ));
    assert_eq!(state.incidents[0].occurrence_count, 3);
}

#[test]
fn success_recovers_connection_incident_without_deleting_history() {
    let mut state = SearchServiceState::new();
    let failed_request = state.begin_initial_status_request();
    state.accept_status_request_at(failed_request, Err(timeout_diagnostic()), UNIX_EPOCH);
    let successful_request = state.request_status_refresh().unwrap();

    state.accept_status_request_at(
        successful_request,
        Ok(healthy_status()),
        UNIX_EPOCH + Duration::from_secs(1),
    );

    assert_eq!(state.endpoint, SearchEndpointState::Connected);
    assert_eq!(state.incidents.len(), 1);
    assert_eq!(
        state.incidents[0].state,
        SearchServiceIncidentState::Recovered
    );
}

#[test]
fn explicit_endpoint_inconsistency_is_confirmed_immediately() {
    let mut state = SearchServiceState::new();
    let request = state.begin_initial_status_request();
    let diagnostic = SearchServiceDiagnostic::new(
        SearchServiceDiagnosticKind::EndpointInvalid,
        "endpoint owner does not match",
    );

    state.accept_status_request_at(request, Err(diagnostic), UNIX_EPOCH);

    assert!(matches!(
        state.endpoint,
        SearchEndpointState::Unavailable { .. }
    ));
}

#[test]
fn recovery_failure_does_not_discard_the_last_confirmed_status() {
    let mut state = SearchServiceState::new();
    let initial_request = state.begin_initial_status_request();
    state.accept_status_request_at(initial_request, Ok(healthy_status()), UNIX_EPOCH);
    let endpoint_before_recovery = state.endpoint.clone();
    let action = state.begin_restart().unwrap();
    let diagnostic = SearchServiceDiagnostic::new(
        SearchServiceDiagnosticKind::RecoveryFailed,
        "systemctl restart failed",
    );

    assert!(state.accept_recovery_completion(action, Err(diagnostic)));

    assert_eq!(state.endpoint, endpoint_before_recovery);
    assert_eq!(state.confirmed_status, Some(healthy_status()));
    assert!(matches!(
        state.recovery,
        SearchServiceRecoveryState::Failed { .. }
    ));
}

#[test]
fn service_phase_and_query_availability_create_only_contract_violations() {
    let unavailable = IndexedQueryAvailability::Unavailable {
        message: "not ready".to_owned(),
    };
    let cases = [
        (SearchServicePhase::Starting, Vec::new()),
        (SearchServicePhase::ShuttingDown, Vec::new()),
        (
            SearchServicePhase::Ready,
            vec![SearchServiceDiagnosticKind::IndexedQueriesUnavailable],
        ),
        (
            SearchServicePhase::Degraded {
                message: "degraded".to_owned(),
            },
            vec![SearchServiceDiagnosticKind::ServiceDegraded],
        ),
        (
            SearchServicePhase::Failed {
                message: "failed".to_owned(),
            },
            vec![SearchServiceDiagnosticKind::ServiceFailed],
        ),
    ];

    for (phase, expected_kinds) in cases {
        let status = SearchServiceStatus {
            phase,
            query_availability: unavailable.clone(),
            index_status: None,
        };
        assert_eq!(
            diagnostics_from_status(&status)
                .into_iter()
                .map(|diagnostic| diagnostic.kind)
                .collect::<Vec<_>>(),
            expected_kinds
        );
    }
}

#[test]
fn repeated_status_issue_counts_only_distinct_lifecycles() {
    let mut state = SearchServiceState::new();
    let degraded_status = SearchServiceStatus {
        phase: SearchServicePhase::Degraded {
            message: "watcher unavailable".to_owned(),
        },
        ..healthy_status()
    };

    for observed_second in 0..2 {
        let request = if observed_second == 0 {
            state.begin_initial_status_request()
        } else {
            state.request_status_refresh().unwrap()
        };
        state.accept_status_request_at(
            request,
            Ok(degraded_status.clone()),
            UNIX_EPOCH + Duration::from_secs(observed_second),
        );
    }

    assert_eq!(state.incidents.len(), 1);
    assert_eq!(state.incidents[0].occurrence_count, 1);
    let recovery_request = state.request_status_refresh().unwrap();
    state.accept_status_request_at(
        recovery_request,
        Ok(healthy_status()),
        UNIX_EPOCH + Duration::from_secs(2),
    );
    let recurrence_request = state.request_status_refresh().unwrap();
    state.accept_status_request_at(
        recurrence_request,
        Ok(degraded_status),
        UNIX_EPOCH + Duration::from_secs(3),
    );
    assert_eq!(state.incidents[0].occurrence_count, 2);
}
