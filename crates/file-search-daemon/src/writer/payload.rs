//! 一批写入有多大：太大的不收，免得占一大块内存。

use crate::database::{IndexedFile, ObservedFileMetadata, ScanFileMutation};
use crate::error::{SearchError, SearchResult};
use crate::extractor::ExtractionStatus;

pub(crate) const MAX_WRITER_FILE_PAYLOAD_BYTES: usize = 2_500_000;

const INDEXED_FILE_FIXED_BYTES: usize = 1_024;

pub(super) fn validate_indexed_file_payload(file: &IndexedFile) -> SearchResult<()> {
    let estimated_bytes = indexed_file_payload_bytes(file);
    if estimated_bytes > MAX_WRITER_FILE_PAYLOAD_BYTES {
        return Err(SearchError::PayloadTooLarge {
            boundary: "indexed file command",
            actual_bytes: estimated_bytes,
            max_bytes: MAX_WRITER_FILE_PAYLOAD_BYTES,
        });
    }
    Ok(())
}

pub(crate) fn scan_file_mutation_bytes(mutation: &ScanFileMutation) -> usize {
    match mutation {
        ScanFileMutation::Observable(file) => indexed_file_payload_bytes(file),
        ScanFileMutation::Inaccessible { scope, file } => indexed_file_payload_bytes(file)
            .saturating_add(scope.as_os_str().as_encoded_bytes().len()),
        ScanFileMutation::ContentCooling(file) | ScanFileMutation::MetadataChanged(file) => {
            observed_metadata_payload_bytes(file)
        }
    }
}

fn observed_metadata_payload_bytes(file: &ObservedFileMetadata) -> usize {
    INDEXED_FILE_FIXED_BYTES
        .saturating_add(file.path.as_os_str().as_encoded_bytes().len())
        .saturating_add(file.mime_type.as_ref().map_or(0, String::len))
        .saturating_add(tags_payload_bytes(&file.tags))
}

fn tags_payload_bytes(tags: &[file_core::Tag]) -> usize {
    tags.iter()
        .map(|tag| tag.name.as_str().len() + tag.color.as_str().len())
        .sum()
}

pub(super) fn validate_scan_file_batch(mutations: &[ScanFileMutation]) -> SearchResult<()> {
    let estimated_bytes = mutations.iter().fold(0_usize, |total, mutation| {
        total.saturating_add(scan_file_mutation_bytes(mutation))
    });
    if mutations.len() > crate::database::MAX_CLASSIFICATION_BATCH_ENTRIES
        || estimated_bytes > MAX_WRITER_FILE_PAYLOAD_BYTES
    {
        return Err(SearchError::PayloadTooLarge {
            boundary: "scan file batch",
            actual_bytes: estimated_bytes,
            max_bytes: MAX_WRITER_FILE_PAYLOAD_BYTES,
        });
    }
    Ok(())
}

fn indexed_file_payload_bytes(file: &IndexedFile) -> usize {
    INDEXED_FILE_FIXED_BYTES
        .saturating_add(file.path.as_os_str().as_encoded_bytes().len())
        .saturating_add(file.parent_path.as_os_str().as_encoded_bytes().len())
        .saturating_add(file.display_name.len())
        .saturating_add(file.mime_type.as_ref().map_or(0, String::len))
        .saturating_add(file.content.as_ref().map_or(0, String::len))
        .saturating_add(extraction_status_bytes(&file.extraction_status))
        .saturating_add(tags_payload_bytes(&file.tags))
}

fn extraction_status_bytes(status: &ExtractionStatus) -> usize {
    match status {
        ExtractionStatus::ReadFailed { message } => message.len(),
        ExtractionStatus::ToolUnavailable { tool }
        | ExtractionStatus::TimedOut { tool }
        | ExtractionStatus::ResourceBudgetExceeded { tool } => tool.len(),
        ExtractionStatus::ToolFailed { tool, message } => tool.len().saturating_add(message.len()),
        ExtractionStatus::Indexed
        | ExtractionStatus::Disabled
        | ExtractionStatus::Unsupported
        | ExtractionStatus::TooLarge
        | ExtractionStatus::NonUtf8 => 0,
    }
}
