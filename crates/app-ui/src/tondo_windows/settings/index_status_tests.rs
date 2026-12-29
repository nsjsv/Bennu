use std::path::{Path, PathBuf};

use file_search::{
    IndexHealth, IndexPhase, IndexStatus, IndexedQueryAvailability, SearchServicePhase,
    SearchServiceStatus,
};

use super::*;
use crate::model::SearchServiceDiagnostic;

const HOME: &str = "/home/user";

fn service_reporting(phase: IndexPhase, health: IndexHealth) -> SearchServiceState {
    let mut service = SearchServiceState::new();
    let request = service.begin_initial_status_request();
    service.accept_status_request(
        request,
        Ok(SearchServiceStatus {
            phase: SearchServicePhase::Ready,
            query_availability: IndexedQueryAvailability::Available,
            index_status: Some(IndexStatus {
                phase,
                visible_indexed_files: 533_868,
                health,
                capabilities: Vec::new(),
                path_configuration: Default::default(),
            }),
        }),
    );
    service
}

fn updating() -> IndexPhase {
    IndexPhase::Updating {
        examined_entries: 89_650,
        current_directory: PathBuf::from("/home/user/Documents/src"),
    }
}

fn line_of(service: &SearchServiceState) -> IndexStatusLine {
    index_status_line(service, Path::new(HOME))
}

#[test]
fn an_updating_index_shows_its_count_progress_and_directory() {
    let line = line_of(&service_reporting(updating(), IndexHealth::Healthy));

    assert_eq!(
        line,
        IndexStatusLine {
            indicator: StatusIndicator::Busy,
            title: "Updating the index".to_owned(),
            detail: Some("89,650 items checked so far".to_owned()),
            current_directory: Some("~/Documents/src".to_owned()),
            indexed_files: Some(533_868),
        }
    );
}

#[test]
fn a_complete_index_shows_a_check_and_its_count() {
    let line = line_of(&service_reporting(
        IndexPhase::Complete,
        IndexHealth::Healthy,
    ));

    assert_eq!(line.indicator, StatusIndicator::UpToDate);
    assert_eq!(line.title, "Index is up to date");
    assert_eq!(line.current_directory, None);
    assert_eq!(line.indexed_files, Some(533_868));
}

#[test]
fn a_reported_problem_replaces_the_progress_but_keeps_the_count() {
    let line = line_of(&service_reporting(
        updating(),
        IndexHealth::Degraded {
            message: "one watch unavailable".to_owned(),
        },
    ));

    assert_eq!(line.indicator, StatusIndicator::Attention);
    assert_eq!(
        line.title,
        diagnostic_title(SearchServiceDiagnosticKind::IndexMaintenanceDegraded)
    );
    assert_eq!(line.current_directory, None);
    assert_eq!(line.indexed_files, Some(533_868));
}

#[test]
fn an_unreachable_service_shows_why_and_no_count() {
    let mut service = service_reporting(IndexPhase::Complete, IndexHealth::Healthy);
    service.endpoint = SearchEndpointState::Unavailable {
        diagnostic: SearchServiceDiagnostic::new(
            SearchServiceDiagnosticKind::EndpointUnavailable,
            "socket missing",
        ),
    };

    let line = line_of(&service);

    assert_eq!(line.indicator, StatusIndicator::Attention);
    assert_eq!(
        line.title,
        diagnostic_title(SearchServiceDiagnosticKind::EndpointUnavailable)
    );
    assert_eq!(line.indexed_files, None);
}

#[test]
fn a_background_refresh_leaves_the_card_unchanged() {
    let mut service = service_reporting(updating(), IndexHealth::Healthy);
    let settled = line_of(&service);

    assert!(service.request_status_refresh().is_some());

    assert_eq!(line_of(&service), settled);
}

#[test]
fn force_restart_is_offered_only_when_the_service_does_not_respond() {
    let mut service = service_reporting(IndexPhase::Complete, IndexHealth::Healthy);
    assert_eq!(force_restart_offer(&service), ForceRestartOffer::Hidden);

    service.endpoint = SearchEndpointState::Rechecking {
        consecutive_failures: 1,
        diagnostic: SearchServiceDiagnostic::new(
            SearchServiceDiagnosticKind::EndpointTimedOut,
            "timed out",
        ),
    };
    assert_eq!(force_restart_offer(&service), ForceRestartOffer::Offered);

    // 点了先问一声（确认框），按钮照旧在，不变字。
    assert!(service.press_force_restart().is_none());
    assert_eq!(
        service.recovery,
        SearchServiceRecoveryState::ConfirmingForceRestart
    );
    assert_eq!(force_restart_offer(&service), ForceRestartOffer::Offered);
}

#[test]
fn diagnostic_copy_uses_stable_user_facing_text() {
    assert_eq!(
        diagnostic_title(SearchServiceDiagnosticKind::EndpointTimedOut),
        "Search service response is delayed"
    );
    assert!(
        diagnostic_recommendation(SearchServiceDiagnosticKind::ComponentIncompatible)
            .contains("reinstall Bennu")
    );
}

#[test]
fn count_formatting_groups_large_index_totals() {
    assert_eq!(format_count(98_765), "98,765");
}
