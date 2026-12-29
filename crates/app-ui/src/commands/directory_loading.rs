use crate::task::Task;
use file_core::{
    discover_directory_with_progress, DirectoryDiscovery, DirectoryDiscoveryBatch, FileError,
    ScanOptions,
};
use file_operations::file_error_text;
use futures::SinkExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

use crate::model::{
    DirectoryEntrySnapshot, DirectoryLoadFailure, DirectoryLoadRequest,
    ExpandedDirectoryLoadRequest, Message,
};
use crate::root_groups::RootGroupsRequest;
use crate::startup_trace;

/// 提示不用比 60 Hz 的一帧更密：再密也看不见。
const DIRECTORY_HINT_MIN_INTERVAL: Duration = Duration::from_millis(16);
const DIRECTORY_LOAD_CHANNEL_SIZE: usize = 8;

#[derive(Debug, Default)]
struct DirectoryHintThrottle {
    last_emitted_at: Option<Instant>,
}

impl DirectoryHintThrottle {
    fn should_emit(&mut self, now: Instant) -> bool {
        let should_emit = self.last_emitted_at.is_none_or(|last_emitted_at| {
            now.saturating_duration_since(last_emitted_at) >= DIRECTORY_HINT_MIN_INTERVAL
        });
        if should_emit {
            self.last_emitted_at = Some(now);
        }
        should_emit
    }
}

pub(crate) fn load_directory_command(
    request: DirectoryLoadRequest,
    options: ScanOptions,
    cancellation: CancellationToken,
    root_groups: Option<RootGroupsRequest>,
) -> Task<Message> {
    directory_command(request, options, cancellation, None, root_groups)
}

/// 重读显示着的目录：落地时选中照着 `shown` 怎么对应到新列表平移（对应关系在后台算）。
pub(crate) fn reload_directory_command(
    request: DirectoryLoadRequest,
    options: ScanOptions,
    cancellation: CancellationToken,
    shown: DirectoryEntrySnapshot,
    root_groups: Option<RootGroupsRequest>,
) -> Task<Message> {
    directory_command(request, options, cancellation, Some(shown), root_groups)
}

fn directory_command(
    request: DirectoryLoadRequest,
    options: ScanOptions,
    cancellation: CancellationToken,
    shown: Option<DirectoryEntrySnapshot>,
    root_groups: Option<RootGroupsRequest>,
) -> Task<Message> {
    Task::stream(bennu_ui_types::stream::channel(
        DIRECTORY_LOAD_CHANNEL_SIZE,
        async move |mut output| {
            let collected = collect_directory_with_hints(
                request.path.clone(),
                options,
                cancellation,
                |batch| {
                    output
                        .try_send(Message::DirectoryDiscoveryBatch(request.clone(), batch))
                        .is_ok()
                },
            )
            .await;
            let authoritative = collected
                .map(|collected| prebuilt(collected, shown.as_ref()).with_root_groups(root_groups));
            let _ = output
                .send(Message::DirectoryEntriesReady(request, authoritative))
                .await;
        },
    ))
}

pub(crate) fn load_expanded_directory_command(
    request: ExpandedDirectoryLoadRequest,
    options: ScanOptions,
    cancellation: CancellationToken,
) -> Task<Message> {
    expanded_directory_command(request, options, cancellation, None)
}

/// 重读显示着的展开目录（见 `reload_directory_command`）。
pub(crate) fn reload_expanded_directory_command(
    request: ExpandedDirectoryLoadRequest,
    options: ScanOptions,
    cancellation: CancellationToken,
    shown: DirectoryEntrySnapshot,
) -> Task<Message> {
    expanded_directory_command(request, options, cancellation, Some(shown))
}

fn expanded_directory_command(
    request: ExpandedDirectoryLoadRequest,
    options: ScanOptions,
    cancellation: CancellationToken,
    shown: Option<DirectoryEntrySnapshot>,
) -> Task<Message> {
    Task::stream(bennu_ui_types::stream::channel(
        DIRECTORY_LOAD_CHANNEL_SIZE,
        async move |mut output| {
            let collected = collect_directory_with_hints(
                request.path.clone(),
                options,
                cancellation,
                |batch| {
                    output
                        .try_send(Message::ExpandedDirectoryDiscoveryBatch(
                            request.clone(),
                            batch,
                        ))
                        .is_ok()
                },
            )
            .await;
            let authoritative = collected.map(|collected| prebuilt(collected, shown.as_ref()));
            let _ = output
                .send(Message::ExpandedDirectoryEntriesReady(
                    request,
                    authoritative,
                ))
                .await;
        },
    ))
}

/// 读完的目录在后台排好、建好索引（重读时另算和显示着那份的对应）。
fn prebuilt(
    collected: CollectedDirectory,
    shown: Option<&DirectoryEntrySnapshot>,
) -> crate::model::PrebuiltDirectoryDiscovery {
    startup_trace::record_directory_collection_hint_counts(
        collected.produced_hint_count,
        collected.accepted_hint_count,
        collected.dropped_hint_count,
    );
    match shown {
        Some(shown) => {
            crate::model::PrebuiltDirectoryDiscovery::build_replacing(collected.discovery, shown)
        }
        None => crate::model::PrebuiltDirectoryDiscovery::build(collected.discovery),
    }
}

struct CollectedDirectory {
    discovery: DirectoryDiscovery,
    produced_hint_count: usize,
    accepted_hint_count: usize,
    dropped_hint_count: usize,
}

async fn collect_directory_with_hints(
    path: PathBuf,
    options: ScanOptions,
    cancellation: CancellationToken,
    mut emit_hint: impl FnMut(DirectoryDiscoveryBatch) -> bool,
) -> Result<CollectedDirectory, DirectoryLoadFailure> {
    startup_trace::mark_once("initial_directory_collection_started");
    let mut produced_hint_count = 0;
    let mut accepted_hint_count = 0;
    let mut hint_throttle = DirectoryHintThrottle::default();
    let discovery = discover_directory_with_progress(path, options, cancellation, |batch| {
        produced_hint_count += 1;
        if hint_throttle.should_emit(Instant::now()) && emit_hint(batch) {
            accepted_hint_count += 1;
        }
    })
    .await
    .map_err(classify_directory_load_failure)?;
    startup_trace::mark_once("initial_directory_collection_finished");
    Ok(CollectedDirectory {
        discovery,
        produced_hint_count,
        accepted_hint_count,
        dropped_hint_count: produced_hint_count - accepted_hint_count,
    })
}

fn classify_directory_load_failure(file_error: FileError) -> DirectoryLoadFailure {
    let reading_failed_with = match &file_error {
        FileError::ReadDirectory { source, .. } | FileError::ReadEntry { source, .. } => {
            Some(source.kind())
        }
        _ => None,
    };
    let message = file_error_text(&file_error);
    match reading_failed_with {
        Some(std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {
            DirectoryLoadFailure::DirectoryUnavailable { message }
        }
        Some(std::io::ErrorKind::PermissionDenied) => DirectoryLoadFailure::AccessDenied,
        _ => DirectoryLoadFailure::ReadFailed { message },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dropped_hints_do_not_change_authoritative_collection() {
        let directory = tempfile::tempdir().unwrap();
        for index in 0..300 {
            std::fs::write(directory.path().join(format!("file-{index:03}.dat")), []).unwrap();
        }

        let collected = collect_directory_with_hints(
            directory.path().to_path_buf(),
            ScanOptions::default(),
            CancellationToken::new(),
            |_| false,
        )
        .await
        .unwrap();

        assert_eq!(collected.discovery.entries.len(), 300);
        assert_eq!(collected.produced_hint_count, 3);
        assert_eq!(collected.accepted_hint_count, 0);
        assert_eq!(collected.dropped_hint_count, 3);
    }

    #[test]
    fn missing_directory_is_classified_as_unavailable() {
        let missing_path = PathBuf::from("/workspace/removed");
        let failure = classify_directory_load_failure(FileError::ReadDirectory {
            path: missing_path,
            source: std::io::Error::from(std::io::ErrorKind::NotFound),
        });

        assert!(matches!(
            failure,
            DirectoryLoadFailure::DirectoryUnavailable { .. }
        ));
    }

    #[test]
    fn permission_denial_is_told_apart_from_other_read_failures() {
        let locked_path = PathBuf::from("/workspace/locked");
        let failure = classify_directory_load_failure(FileError::ReadDirectory {
            path: locked_path.clone(),
            source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        });
        assert_eq!(failure, DirectoryLoadFailure::AccessDenied);

        let failure = classify_directory_load_failure(FileError::ReadDirectory {
            path: locked_path,
            source: std::io::Error::other("input/output error"),
        });
        assert!(matches!(failure, DirectoryLoadFailure::ReadFailed { .. }));
    }
    #[test]
    fn hint_throttle_emits_immediately_and_after_interval() {
        let start = Instant::now();
        let mut throttle = DirectoryHintThrottle::default();

        assert!(throttle.should_emit(start));
        assert!(
            !throttle.should_emit(start + DIRECTORY_HINT_MIN_INTERVAL - Duration::from_millis(1))
        );
        assert!(throttle.should_emit(start + DIRECTORY_HINT_MIN_INTERVAL));
    }

    #[test]
    fn hint_throttle_does_not_emit_before_the_previous_hint() {
        let start = Instant::now();
        let mut throttle = DirectoryHintThrottle::default();

        assert!(throttle.should_emit(start));
        assert!(!throttle.should_emit(start - DIRECTORY_HINT_MIN_INTERVAL));
    }
}
