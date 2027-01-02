use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::{fs, io};

use file_core::{
    batch_rename_paths, check_transfer_conflicts, copy_path, copy_path_with_options,
    create_archive_with_controls_and_progress, create_archive_with_progress, create_directory,
    delete_path_permanently, discover_directory_with_progress, extract_archive_with_progress,
    is_transfer_target_available, move_path_with_options, rename_entry, resolve_directory_metadata,
    scan_directory, scan_directory_with_progress, sort_discovered_entry_indices, sort_entries,
    sort_is_ready, watch_directory, ArchiveCompressionLevel, ArchiveCreationRequest,
    ArchiveExtractionPlacement, ArchiveExtractionRequest, ArchiveFormat, ArchivePassword,
    ArchiveProgress, BatchRenameItem, DirectoryEntry, DirectoryMetadataAvailability,
    DirectoryMetadataRequest, DirectoryMetadataRequirement, DirectoryMetadataState,
    DirectoryWatcher, EntryMetadata, FileError, FileKind, FileOperationControls,
    FileOperationRunState, FileTransferOptions, Refusal, ResolvedEntryChange, ScanOptions,
    SortDirection, SortField, TransferConflictCheck, TransferConflictStrategy,
};
use tempfile::tempdir;

fn entry(path: PathBuf, kind: FileKind, len: u64, is_hidden: bool) -> DirectoryEntry {
    DirectoryEntry::new(
        path,
        kind,
        EntryMetadata {
            len,
            modified: None,
            ..EntryMetadata::default()
        },
        is_hidden,
    )
}

fn names(entries: &[DirectoryEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| entry.name().to_string_lossy().into_owned())
        .collect()
}

#[path = "core/archive.rs"]
mod archive;
#[path = "core/archive_creation.rs"]
mod archive_creation;
#[path = "core/archive_formats.rs"]
mod archive_formats;
#[path = "core/archive_members.rs"]
mod archive_members;
#[path = "core/archive_round_trip.rs"]
mod archive_round_trip;
#[path = "core/archive_tar.rs"]
mod archive_tar;
#[path = "core/hidden_list.rs"]
mod hidden_list;
#[path = "core/ops.rs"]
mod ops;
#[path = "core/planted.rs"]
mod planted;
#[path = "core/scan.rs"]
mod scan;
#[path = "core/sort.rs"]
mod sort;
#[path = "core/transfer_fidelity.rs"]
mod transfer_fidelity;
#[path = "core/watch.rs"]
mod watch;
