/// 后台工作向界面上报进度的最短间隔：进度条不需要 60Hz，100ms 已足够平滑。
/// 文件操作执行器与网络预览下载共用这一个值，避免各自硬编码后漂移。
pub const PROGRESS_REPORT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

pub mod app_dirs;
pub mod archive;
pub mod archive_extraction;
pub mod archive_listing;
pub mod archive_progress;
#[cfg(test)]
mod archive_test_fixtures;
pub mod archive_vfs;
pub mod byte_progress;
pub mod checksum;
pub mod data_dir_migration;
pub mod decode_budget;
pub mod directory_metadata;
pub mod directory_usage;
pub mod entry;
pub mod entry_naming;
mod entry_record;
pub mod external_tools;
pub mod git_status;
pub mod image_decode;
pub mod log_detail;
pub mod media;
pub mod mime;
pub mod mount_table;
pub mod ops;
pub mod pinyin_initials;
pub mod scan;
mod seven_zip_job;
pub mod seven_zip_password;
pub mod sort;
pub mod tags;
mod tar_job;
pub mod text_encoding;
pub mod transfer_conflict;
pub mod trash_bin;
pub mod type_ahead;
pub mod type_family;
pub mod volume;
pub mod watch;

pub use archive::{
    create_archive_with_controls_and_progress, create_archive_with_progress,
    ArchiveCompressionLevel, ArchiveCreationRequest, ArchiveFormat, ArchivePassword,
};
pub use archive_extraction::{
    archive_extraction_format_for_path, archive_folder_name, extract_archive,
    extract_archive_with_controls_and_progress, extract_archive_with_progress,
    inspect_archive_extraction, is_supported_archive_path, ArchiveExtractionFormat,
    ArchiveExtractionPlacement, ArchiveExtractionRequest, ExtractedArchive,
};
pub use archive_listing::{
    list_archive_members, list_archive_members_with_format, sniff_archive_extraction_format,
    ArchiveListingEntry,
};
pub use archive_progress::{ArchiveEntryProgress, ArchiveProgress};
pub use archive_vfs::{
    archive_path_identity, extract_archive_members_with_controls_and_progress,
    materialize_archive_member_for_open, real_directory_outside_archive,
    ArchiveMemberExtractionRequest, ArchivePathIdentity,
};
pub use checksum::{
    algorithms_matching_digest, compute_file_checksums, find_checksum_entry, is_plausible_digest,
    parse_checksum_file, ChecksumAlgorithm, ChecksumFileContent, ChecksumFileEntry,
    ChecksumProgress, FileChecksums, ALL_CHECKSUM_ALGORITHMS,
};
pub use directory_metadata::{
    group_name, resolve_directory_metadata, status_changed, user_name, DirectoryFilesystemMetadata,
    DirectoryIdentityNames, DirectoryMetadataRequest, DirectoryMetadataRequirement,
    DirectoryMetadataResolution, DirectoryMetadataResolver, DirectoryMetadataState,
    DirectoryMetadataUnavailable, DiscoveredDirectoryEntry,
};
pub use directory_usage::{
    DirectoryUsage, HiddenEntries, UsageMeasurement, UsageProgress, UsageSnapshot,
};
pub use entry::{
    read_entry_tags, DirectoryEntry, DirectoryMetadataAvailability, EntryMetadata, FileKind,
};
pub use entry_naming::{
    entry_name_candidates, entry_name_with_suffix, entry_stem, validate_entry_name,
    EntryNameCandidates, EntryNameKind, InvalidEntryName, ENTRY_NAME_LAST_CANDIDATE_NUMBER,
};
pub use external_tools::ExternalTool;
pub use media::{
    is_video_content, is_video_file, media_by_name, ImageKind, MediaByName, RasterSource,
};
pub use ops::{
    available_conversion_encoders, batch_rename_paths, convert_file_with_controls, copy_path,
    copy_path_with_options, create_directory, create_empty_file, create_file_with_contents,
    delete_path_permanently, durable_direct_move_commit, locate_media_tool, media_duration,
    persist_source_manifests, rename_entry, run_recoverable_segment, run_recoverable_transfer,
    settle_failed_recoverable_transfers, ArtifactOwner, ArtifactToken, AudioChannelSpec,
    AudioTargetFormat, BackupCreationTransfer, BatchRenameItem, CommitPayload, CommitTransfer,
    CommittedTransfer, CompletedBatchRename, CompletedTarget, ConversionEncoderAvailability,
    ConversionQualityPreset, ConversionRequest, ConversionTarget, ConvertedFile, CopyProgress,
    DurableDirectMoveCommit, FileIdentity, FileObjectKind, FileOperationControls,
    FileOperationRunState, FileTransferOptions, ImageTargetFormat, MediaEdits,
    MergeChildCompletion, MergeChildOutcome, MergeTransfer, OutputLocation, OwnedArtifact,
    OwnedArtifactKind, OwnedArtifactPlan, PhotoMetadata, PreparedTransfer, ProgressSender,
    QualitySpec, RecoverableTransferError, RecoverableTransferOperation,
    RecoverableTransferOutcome, RecoverableTransferRequest, RenamedDirectMove, ResizeSpec,
    RetiredSource, SourceDisposition, SourceManifest, SourceManifestEntry, SourceRetirementPlan,
    StagedSourceLocation, StagingTransfer, TransferCheckpoint, TransferConflictStrategy,
    TransferExecutionKind, TransferFailureIntent, TransferJournal, TransferJournalError,
    TransferJournalFuture, TransferJournalMutation, TransferJournalRecord, TransferSegmentEvent,
    TransferTransition, TransferWorkKey, TrimRange, UnrestoredEntry, VideoRotation, VideoSound,
    VideoTargetFormat,
};
pub use ops::{
    create_directory_at_available_name, create_empty_file_at_available_name,
    create_file_with_contents_at_available_name,
};
pub use ops::{
    create_directory_tree, create_symbolic_links, gather_entries_into_new_directory,
    restore_gathered_entries, CreatedDirectoryTree, EntryMove, EntryStepPacer, GatheredEntries,
    LeftoverEntry, RestoredGatheredEntries, SymbolicLinkRequest,
};
pub use ops::{
    CopiedTarget, MetadataKind, MetadataLossSample, MetadataLossSummary, METADATA_LOSS_SAMPLE_LIMIT,
};
pub use ops::{transfer_space_shortage, SpaceShortage};
pub use ops::{
    move_path_with_options, TransferOperation, TransferRequest, TransferSurvey, TransferTally,
};
pub use scan::{
    discover_directory_with_progress, is_hidden_name, revealed_hidden_entries, scan_directory,
    scan_directory_with_progress, DirectoryDiscovery, DirectoryDiscoveryBatch, DirectoryScan,
    DirectoryScanBatch, FileError, ScanOptions, ScanWarning,
};
pub use sort::{
    compare_entries, compare_names, discovered_sort_is_ready, sort_discovered_entry_indices, sort_entries,
    SortDirection, SortField,
};
pub use tags::{
    change_tags, read_tags, tag_key, TagAccessError, TagChange, TagChangeReport, TagName,
    TagNameError, TAGS_ATTRIBUTE,
};
pub use transfer_conflict::{
    check_transfer_conflicts, is_transfer_target_available, TransferConflictCheck,
    TransferConflictItem, TransferConflictMetadata,
};
pub use trash_bin::{
    delete_trash_entry, empty_trash, empty_trash_with_cancellation, restore_trash_entry,
    scan_trash, scan_trash_with_cancellation, trash_path, TrashEntry, TrashRestoreEntry, TrashScan,
    TrashVerificationBatch,
};
pub use type_family::{type_family_by_name, TypeFamily};
pub use volume::{volume_usage, VolumeUsage};
pub use watch::{watch_directory, DirectoryEntryChanges, DirectoryWatcher, ResolvedEntryChange};
