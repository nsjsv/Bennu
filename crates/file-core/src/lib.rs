/// 后台工作向界面上报进度的最短间隔：进度条不需要 60Hz，100ms 已足够平滑。
/// 文件操作执行器与网络预览下载共用这一个值，避免各自硬编码后漂移。
pub const PROGRESS_REPORT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

pub mod app_dirs;
pub mod archive;
pub mod archive_check;
pub mod archive_extraction;
pub mod archive_listing;
pub mod archive_progress;
#[cfg(test)]
mod archive_test_fixtures;
pub mod archive_vfs;
pub mod byte_progress;
pub mod checksum;
mod chosen_icon;
pub mod data_dir_migration;
pub mod directory_metadata;
pub mod directory_usage;
pub mod entry;
pub mod entry_naming;
mod entry_record;
mod extended_attributes;
pub mod external_tools;
pub mod folder_style;
pub mod git_status;
mod hidden_names;
pub mod log_detail;
pub mod media;
pub mod mime;
pub mod mount_table;
pub mod native_program;
pub mod ops;
pub mod pinyin;
mod regular_file;
pub mod scan;
mod seven_zip_job;
pub mod seven_zip_password;
pub mod sort;
pub mod tags;
mod tar_job;
pub mod text_encoding;
mod tool_names;
pub mod transfer_conflict;
pub mod trash_bin;
pub mod type_ahead;
pub mod type_family;
pub mod volume;
pub mod watch;
pub mod whole_file;
pub mod writers;

pub use archive::{
    create_archive_with_controls_and_progress, create_archive_with_progress,
    ArchiveCompressionLevel, ArchiveCreationRequest, ArchiveFormat, ArchivePassword,
};
pub use archive_check::{check_archive_with_controls_and_progress, ArchiveCheckRequest};
pub use archive_extraction::{
    archive_extraction_format_for_path, archive_folder_name, archive_kind_for_path,
    archive_opens_as_folder, extract_archive, extract_archive_with_controls_and_progress,
    extract_archive_with_progress, inspect_archive, is_supported_archive_path,
    ArchiveExtractionFormat, ArchiveExtractionPlacement, ArchiveExtractionRequest, ArchiveKind,
    ExtractedArchive,
};
pub use archive_listing::{
    list_archive_members, list_archive_members_with_format, sniff_archive_extraction_format,
    ArchiveListingEntry,
};
pub use archive_progress::ArchiveProgress;
pub use archive_vfs::{
    archive_path_identity, extract_archive_members_with_controls_and_progress,
    materialize_archive_member_for_open, real_directory_outside_archive,
    ArchiveMemberExtractionRequest, ArchiveMembership, ArchivePathIdentity,
};
pub use checksum::{
    algorithms_matching_digest, compute_file_checksums, find_checksum_entry, is_plausible_digest,
    parse_checksum_file, ChecksumAlgorithm, ChecksumFileContent, ChecksumFileEntry,
    ChecksumProgress, FileChecksums, ALL_CHECKSUM_ALGORITHMS,
};
pub use chosen_icon::ChosenIcon;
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
    read_entry_attributes, DirectoryEntry, DirectoryMetadataAvailability, EntryMetadata,
    EntrySighting, FileKind, LinkTarget,
};
pub use entry_naming::{
    entry_name_candidates, entry_name_with_suffix, entry_stem, hidden_sibling_path,
    validate_entry_name, EntryNameCandidates, EntryNameKind, InvalidEntryName,
    ENTRY_NAME_LAST_CANDIDATE_NUMBER,
};
pub use extended_attributes::AttributeAccessError;
pub use external_tools::ExternalTool;
pub use folder_style::{
    change_folder_styles, read_folder_style, FolderCover, FolderEmblem, FolderStyle,
    FolderStyleChangeReport, FolderStyleEdit,
};
pub use hidden_names::{is_dot_name, HiddenNames};
pub use media::{
    is_video_content, is_video_file, media_by_name, ImageKind, MediaByName, RasterSource,
};
pub use ops::{
    available_conversion_encoders, batch_rename_paths, convert_file_with_controls, copy_path,
    copy_path_with_options, create_directory, delete_path_permanently, locate_media_tool,
    media_facts, preview_conversion, rename_entry, AudioChannelSpec, AudioEncoder,
    AudioTargetFormat, BatchRenameItem, Carry, ChromaSampling, ColorRange, ColorSpace,
    CompletedBatchRename, ConversionEncoderAvailability, ConversionPreview,
    ConversionQualityPreset, ConversionRequest, ConversionTarget, ConvertedFile, CopyProgress,
    Crop, Deinterlace, Dimensions, EncodeTuning, ExtraArgs, ExtraArgsError, FastStart,
    FileOperationControls, FileOperationRunState, FileTransferOptions, FilterStrength, Flip,
    FrameHandling, ImageCompression, ImageTargetFormat, JpegScan, Loudness, MediaEdits, MediaFacts,
    OutputLocation, Passes, PhotoMetadata, ProgressSender, QualitySpec, RateControl, ResizeSpec,
    Scaler, ToneMap, TrackChoice, TransferConflictStrategy, TrimRange, UnrestoredEntry,
    VideoEncoder, VideoEncoderTraits, VideoRotation, VideoSound, VideoTargetFormat,
};
pub use ops::{
    copy_without_photo_location, create_directory_at_available_name,
    create_empty_file_at_available_name, create_file_with_contents_at_available_name,
    image_long_edge, PhotoLocationCopy,
};
pub use ops::{
    create_directory_tree, create_symbolic_links, gather_entries_into_new_directory,
    make_missing_directories, restore_gathered_entries, CreatedDirectoryTree, EntryMove,
    EntryStepPacer, GatheredEntries, LeftoverEntry, RestoredGatheredEntries, SymbolicLinkRequest,
};
pub use ops::{
    move_path_with_options, refuse_mounts_inside, rename_to_free_name, MountedInside, MovedSources,
    SpaceShortage, TransferOperation, TransferRequest, TransferStrategyEngine, TransferSurvey,
    TransferTally, WrittenFilesystems,
};
pub use ops::{
    CopiedTarget, MetadataKind, MetadataLossSample, MetadataLossSummary, StoppedTransfer,
    METADATA_LOSS_SAMPLE_LIMIT,
};
pub use scan::{
    discover_directory_with_progress, scan_directory, scan_directory_with_progress, ArchiveDamage,
    DirectoryDiscovery, DirectoryDiscoveryBatch, DirectoryScan, DirectoryScanBatch, FileError,
    Refusal, ScanOptions, ScanWarning,
};
pub use sort::{
    compare_entries, compare_names, sort_by_standing, sort_discovered_entry_indices, sort_entries,
    sort_entry_indices, sort_is_ready, SortDirection, SortField, SortStanding, TypeStanding,
    TypeSuffix,
};
pub use tags::{
    apply_tag_edits, change_file_tags, read_tags, renamed_tags, replay_file_tags, tag_in_scope,
    tag_key, tag_levels, FileTagChange, Tag, TagBranch, TagChange, TagColor, TagEdit, TagName,
    TagNameError, TAGS_ATTRIBUTE, TAG_COLORS_ATTRIBUTE,
};
pub use transfer_conflict::{
    check_transfer_conflicts, claim_keep_both_targets, is_transfer_target_available,
    TransferConflictCheck, TransferConflictItem, TransferConflictMetadata,
};
pub use trash_bin::{
    delete_trash_entry, empty_trash, empty_trash_with_cancellation, restore_trash_entry,
    scan_trash, scan_trash_with_cancellation, trash_has_entries, trash_path, trash_paths,
    TrashEntry, TrashRestoreEntry, TrashScan, TrashVerificationBatch,
};
pub use type_family::{type_family_by_name, TypeFamily};
pub use volume::{volume_usage, VolumeUsage};
pub use watch::{watch_directory, DirectoryEntryChanges, DirectoryWatcher, ResolvedEntryChange};
