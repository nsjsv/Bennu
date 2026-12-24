use std::path::Path;
use std::time::SystemTime;


use crate::formatting::{format_file_size, format_middle_ellipsized_text, format_system_time};
use crate::model::{
    TransferConflictItem, TransferConflictMetadata,
};

const TRANSFER_CONFLICT_PATH_MAX_CHARS: usize = 32;
const TRANSFER_CONFLICT_NAME_MAX_CHARS: usize = 48;

pub(crate) fn conflict_title(conflict: &TransferConflictItem) -> String {
    let file_name = conflict
        .target
        .file_name()
        .or_else(|| conflict.source.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".to_owned());
    let file_name = format_middle_ellipsized_text(&file_name, TRANSFER_CONFLICT_NAME_MAX_CHARS);
    if conflict.target_metadata.is_directory {
        tr!(
            "This folder already contains a folder named \"%1\".",
            file_name
        )
    } else {
        tr!(
            "This folder already contains a file named \"%1\".",
            file_name
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum ConflictFileSectionKind {
    Existing,
    Incoming,
}

pub(crate) fn conflict_section_title(
    section_kind: ConflictFileSectionKind,
    metadata: &TransferConflictMetadata,
    path: &Path,
) -> String {
    let directory = path
        .parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let directory = format_middle_ellipsized_text(&directory, TRANSFER_CONFLICT_PATH_MAX_CHARS);

    match (section_kind, metadata.is_directory) {
        (ConflictFileSectionKind::Existing, false) => {
            tr!("Replace the existing file in \"%1\"", directory)
        }
        (ConflictFileSectionKind::Existing, true) => {
            tr!("Replace the existing folder in \"%1\"", directory)
        }
        (ConflictFileSectionKind::Incoming, false) => tr!("Use the following file?"),
        (ConflictFileSectionKind::Incoming, true) => tr!("Use the following folder?"),
    }
}

pub(crate) fn conflict_size_label(metadata: &TransferConflictMetadata) -> String {
    if metadata.is_directory {
        tr!("Size: folder")
    } else {
        tr!(
            "Size: %1 (%2 bytes)",
            format_file_size(metadata.len),
            metadata.len
        )
    }
}

pub(crate) fn conflict_modified_label(modified: Option<SystemTime>) -> String {
    modified
        .map(|time| tr!("Modified: %1", format_system_time(time)))
        .unwrap_or_else(|| tr!("Modified: unknown"))
}

