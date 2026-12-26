//! 修搜索服务：先客气地重启，不行再整组杀掉，换上来的还是不对就直说。

use std::path::{Path, PathBuf};
use std::time::Duration;

use file_search::{
    daemon_build_id, read_service_request, write_service_event, IndexedQueryAvailability,
    SearchRuntimeIdentity, SearchServiceEvent, SearchServicePhase, SearchServiceRequest,
    SearchServiceStatus, PROTOCOL_VERSION,
};
use tempfile::tempdir;
use tokio::net::UnixListener;

use crate::model::{SearchServiceDiagnosticKind, SearchServiceRecoveryAction};

use super::{
    assert_search_endpoint_server_completed, create_systemctl_test_peer,
    create_valid_search_cgroup, spawn_compatible_endpoint, valid_snapshot_text,
};

use crate::commands::search_service_systemd::SearchUnitController;

fn create_sequenced_recovery_systemctl(
    temporary_directory: &Path,
    initial_snapshot: &str,
    replacement_snapshot: &str,
) -> (PathBuf, PathBuf) {
    let systemctl_log_path = temporary_directory.join("recovery-systemctl.log");
    let show_count_path = temporary_directory.join("recovery-show-count");
    let systemctl_script = format!(
        "#!/usr/bin/env bash\nprintf '%s\\n' \"$*\" >>\"{}\"\nif [[ \"$*\" == *\" show bennu-search.service\" ]]; then\n    if [[ -f \"{}\" ]]; then\n        read -r show_count <\"{}\"\n    else\n        show_count=0\n    fi\n    if (( show_count == 0 )); then\n        printf '%s' '{}'\n    else\n        printf '%s' '{}'\n    fi\n    printf '%s' \"$((show_count + 1))\" >\"{}\"\nfi\n",
        systemctl_log_path.display(),
        show_count_path.display(),
        show_count_path.display(),
        initial_snapshot,
        replacement_snapshot,
        show_count_path.display(),
    );
    let systemctl_path =
        create_systemctl_test_peer(temporary_directory, "recovery-systemctl", &systemctl_script);
    (systemctl_path, systemctl_log_path)
}

#[tokio::test]
async fn incompatible_endpoint_is_restarted_only_once_before_compatibility() {
    let temporary_directory = tempdir().unwrap();
    let cgroup_root = temporary_directory.path().join("cgroup");
    create_valid_search_cgroup(&cgroup_root).await;
    let systemctl_log_path = temporary_directory.path().join("systemctl.log");
    let snapshot_text =
        valid_snapshot_text().replace("MainPID=42", &format!("MainPID={}", std::process::id()));
    let systemctl_script = format!(
        "#!/usr/bin/env bash\nprintf '%s\\n' \"$*\" >>\"{}\"\nif [[ \"$*\" == *\" show bennu-search.service\" ]]; then\n    printf '%s' '{}'\nfi\n",
        systemctl_log_path.display(),
        snapshot_text
    );
    let systemctl_path =
        create_systemctl_test_peer(temporary_directory.path(), "systemctl", &systemctl_script);

    let socket_path = temporary_directory.path().join("search.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    let expected_status = SearchServiceStatus {
        phase: SearchServicePhase::Ready,
        query_availability: IndexedQueryAvailability::Available,
        index_status: None,
    };
    let served_status = expected_status.clone();
    // restart 等新进程报就绪才返回：重启前旧版本答一次，重启后一次就是新版本。
    let endpoint_server = tokio::spawn(async move {
        for connection_index in 0..2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            assert_eq!(
                read_service_request(&mut stream).await.unwrap(),
                SearchServiceRequest::Version
            );
            let compatible = connection_index == 1;
            write_service_event(
                &mut stream,
                &SearchServiceEvent::Version {
                    protocol: if compatible {
                        PROTOCOL_VERSION
                    } else {
                        PROTOCOL_VERSION - 1
                    },
                    build: if compatible {
                        daemon_build_id()
                    } else {
                        "installed-old-build".to_owned()
                    },
                },
            )
            .await
            .unwrap();
            if compatible {
                assert_eq!(
                    read_service_request(&mut stream).await.unwrap(),
                    SearchServiceRequest::Status
                );
                write_service_event(
                    &mut stream,
                    &SearchServiceEvent::Status(served_status.clone()),
                )
                .await
                .unwrap();
            }
        }
    });
    let unit_controller = SearchUnitController {
        runtime_identity: SearchRuntimeIdentity::Release,
        systemctl_executable: systemctl_path,
        cgroup_root,
    };

    let service_status = super::super::ensure_search_service_with(&unit_controller, &socket_path)
        .await
        .unwrap();

    assert_eq!(service_status, expected_status);
    assert_search_endpoint_server_completed(endpoint_server).await;
    let systemctl_log = tokio::fs::read_to_string(systemctl_log_path).await.unwrap();
    assert_eq!(
        systemctl_log
            .lines()
            .filter(|line| line.ends_with("restart bennu-search.service"))
            .count(),
        1
    );
}

#[tokio::test]
async fn graceful_recovery_restarts_once_without_sending_sigkill() {
    let temporary_directory = tempdir().unwrap();
    let cgroup_root = temporary_directory.path().join("cgroup");
    create_valid_search_cgroup(&cgroup_root).await;
    let replacement_pid = std::process::id();
    let initial_pid = if replacement_pid == 42 { 43 } else { 42 };
    let initial_snapshot =
        valid_snapshot_text().replace("MainPID=42", &format!("MainPID={initial_pid}"));
    let replacement_snapshot =
        valid_snapshot_text().replace("MainPID=42", &format!("MainPID={replacement_pid}"));
    let (systemctl_executable, systemctl_log_path) = create_sequenced_recovery_systemctl(
        temporary_directory.path(),
        &initial_snapshot,
        &replacement_snapshot,
    );
    let socket_path = temporary_directory.path().join("recovery.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    let expected_status = SearchServiceStatus {
        phase: SearchServicePhase::Ready,
        query_availability: IndexedQueryAvailability::Available,
        index_status: None,
    };
    let endpoint_server = spawn_compatible_endpoint(listener, expected_status.clone());
    let unit_controller = SearchUnitController {
        runtime_identity: SearchRuntimeIdentity::Release,
        systemctl_executable,
        cgroup_root,
    };

    let status = crate::commands::search_service_recovery::recover_search_service_with(
        &unit_controller,
        &socket_path,
        SearchServiceRecoveryAction::Restart,
    )
    .await
    .unwrap();

    assert_eq!(status, expected_status);
    assert_search_endpoint_server_completed(endpoint_server).await;
    let systemctl_log = tokio::fs::read_to_string(systemctl_log_path).await.unwrap();
    let mutation_actions = systemctl_log
        .lines()
        .filter(|line| !line.ends_with("show bennu-search.service"))
        .collect::<Vec<_>>();
    assert_eq!(
        mutation_actions,
        [
            "--user --no-pager daemon-reload",
            "--user --no-pager restart bennu-search.service",
        ]
    );
}

#[tokio::test]
async fn force_recovery_kills_the_whole_control_group_before_restart() {
    let temporary_directory = tempdir().unwrap();
    let cgroup_root = temporary_directory.path().join("cgroup");
    create_valid_search_cgroup(&cgroup_root).await;
    let replacement_pid = std::process::id();
    let initial_pid = if replacement_pid == 42 { 43 } else { 42 };
    let initial_snapshot =
        valid_snapshot_text().replace("MainPID=42", &format!("MainPID={initial_pid}"));
    let replacement_snapshot =
        valid_snapshot_text().replace("MainPID=42", &format!("MainPID={replacement_pid}"));
    let (systemctl_executable, systemctl_log_path) = create_sequenced_recovery_systemctl(
        temporary_directory.path(),
        &initial_snapshot,
        &replacement_snapshot,
    );
    let socket_path = temporary_directory.path().join("force-recovery.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    let expected_status = SearchServiceStatus {
        phase: SearchServicePhase::Ready,
        query_availability: IndexedQueryAvailability::Available,
        index_status: None,
    };
    let endpoint_server = spawn_compatible_endpoint(listener, expected_status.clone());
    let unit_controller = SearchUnitController {
        runtime_identity: SearchRuntimeIdentity::Release,
        systemctl_executable,
        cgroup_root,
    };

    let status = crate::commands::search_service_recovery::recover_search_service_with(
        &unit_controller,
        &socket_path,
        SearchServiceRecoveryAction::ForceRestart,
    )
    .await
    .unwrap();

    assert_eq!(status, expected_status);
    assert_search_endpoint_server_completed(endpoint_server).await;
    let systemctl_log = tokio::fs::read_to_string(systemctl_log_path).await.unwrap();
    let mutation_actions = systemctl_log
        .lines()
        .filter(|line| !line.ends_with("show bennu-search.service"))
        .collect::<Vec<_>>();
    assert_eq!(
        mutation_actions,
        [
            "--user --no-pager --signal=SIGKILL --kill-whom=all kill bennu-search.service",
            "--user --no-pager reset-failed bennu-search.service",
            "--user --no-pager daemon-reload",
            "--user --no-pager restart bennu-search.service",
        ]
    );
}

#[tokio::test]
async fn force_recovery_stops_after_a_systemctl_kill_failure() {
    let temporary_directory = tempdir().unwrap();
    let systemctl_log_path = temporary_directory.path().join("failed-systemctl.log");
    let systemctl_script = format!(
        "#!/usr/bin/env bash\nprintf '%s\\n' \"$*\" >>\"{}\"\nif [[ \"$*\" == *\" show bennu-search.service\" ]]; then\n    printf '%s' '{}'\nelif [[ \"$*\" == *\" kill bennu-search.service\" ]]; then\n    printf '%s\\n' 'permission denied' >&2\n    exit 17\nfi\n",
        systemctl_log_path.display(),
        valid_snapshot_text(),
    );
    let systemctl_path = create_systemctl_test_peer(
        temporary_directory.path(),
        "failed-systemctl",
        &systemctl_script,
    );
    let unit_controller = SearchUnitController {
        runtime_identity: SearchRuntimeIdentity::Release,
        systemctl_executable: systemctl_path,
        cgroup_root: temporary_directory.path().join("unused-cgroup"),
    };

    let error = crate::commands::search_service_recovery::recover_search_service_with(
        &unit_controller,
        &temporary_directory.path().join("unused.sock"),
        SearchServiceRecoveryAction::ForceRestart,
    )
    .await
    .unwrap_err();

    assert_eq!(error.kind, SearchServiceDiagnosticKind::RecoveryFailed);
    assert!(error
        .technical_detail
        .contains("systemctl --user kill bennu-search.service failed"));
    assert!(error.technical_detail.contains("permission denied"));
    assert!(error.technical_detail.contains("before recovery:"));
    let systemctl_log = tokio::fs::read_to_string(systemctl_log_path).await.unwrap();
    assert_eq!(
        systemctl_log.lines().collect::<Vec<_>>(),
        [
            "--user --no-pager --property=ActiveState --property=SubState --property=MainPID --property=ControlGroup --property=MemoryHigh --property=MemoryMax --property=MemorySwapMax --property=Slice --property=CPUQuotaPerSecUSec --property=Result --property=ExecMainStatus --property=NRestarts --property=FragmentPath --property=DropInPaths --property=ExecStart show bennu-search.service",
            "--user --no-pager --signal=SIGKILL --kill-whom=all kill bennu-search.service",
        ]
    );
}

#[tokio::test]
async fn recovery_immediately_reports_an_incompatible_replacement_endpoint() {
    let temporary_directory = tempdir().unwrap();
    let cgroup_root = temporary_directory.path().join("cgroup");
    create_valid_search_cgroup(&cgroup_root).await;
    let replacement_pid = std::process::id();
    let initial_pid = if replacement_pid == 42 { 43 } else { 42 };
    let initial_snapshot =
        valid_snapshot_text().replace("MainPID=42", &format!("MainPID={initial_pid}"));
    let replacement_snapshot =
        valid_snapshot_text().replace("MainPID=42", &format!("MainPID={replacement_pid}"));
    let (systemctl_executable, _) = create_sequenced_recovery_systemctl(
        temporary_directory.path(),
        &initial_snapshot,
        &replacement_snapshot,
    );
    let socket_path = temporary_directory
        .path()
        .join("incompatible-recovery.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    let endpoint_server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert_eq!(
            read_service_request(&mut stream).await.unwrap(),
            SearchServiceRequest::Version
        );
        write_service_event(
            &mut stream,
            &SearchServiceEvent::Version {
                protocol: PROTOCOL_VERSION - 1,
                build: daemon_build_id(),
            },
        )
        .await
        .unwrap();
    });
    let unit_controller = SearchUnitController {
        runtime_identity: SearchRuntimeIdentity::Release,
        systemctl_executable,
        cgroup_root,
    };

    let error = tokio::time::timeout(
        Duration::from_secs(1),
        crate::commands::search_service_recovery::recover_search_service_with(
            &unit_controller,
            &socket_path,
            SearchServiceRecoveryAction::Restart,
        ),
    )
    .await
    .expect("a stable incompatible replacement is not a transient readiness failure")
    .unwrap_err();

    assert_eq!(
        error.kind,
        SearchServiceDiagnosticKind::ComponentIncompatible,
        "unexpected recovery diagnostic: {}",
        error.technical_detail
    );
    assert!(error
        .technical_detail
        .contains(&format!("expected_protocol={PROTOCOL_VERSION}")));
    assert!(error
        .technical_detail
        .contains(&format!("actual_protocol={}", PROTOCOL_VERSION - 1)));
    assert!(error
        .technical_detail
        .contains(&format!("expected_build={}", daemon_build_id())));
    assert!(error
        .technical_detail
        .contains(&format!("actual_build={}", daemon_build_id())));
    assert!(error
        .technical_detail
        .contains("reinstall the search service components"));
    assert_search_endpoint_server_completed(endpoint_server).await;
}
