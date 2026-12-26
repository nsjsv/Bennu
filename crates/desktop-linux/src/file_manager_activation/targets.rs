//! 别的程序让我们打开的路径：地址解成路径，分清是文件夹还是文件，坏的不收。

use std::collections::{HashMap, HashSet};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use url::Url;

use super::{fdo_request_error, LocalRequestError, LocalWorkspaceRequest, LocalWorkspaceTab};

pub(super) const MAX_ACTIVATION_TARGETS: usize = 256;
pub(super) const MAX_ACTIVATION_PATH_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub(super) enum WorkspaceClassification {
    CliPaths,
    Folders,
    Items,
}

pub(super) fn classify_workspace(
    paths: Vec<PathBuf>,
    classification: WorkspaceClassification,
) -> Result<LocalWorkspaceRequest, LocalRequestError> {
    let mut tabs = Vec::<LocalWorkspaceTab>::new();
    let mut tab_indices = HashMap::<PathBuf, usize>::new();
    let mut seen_targets = HashSet::new();

    for path in paths {
        validate_absolute_path(&path)?;
        if !seen_targets.insert(path.clone()) {
            continue;
        }
        let (directory, selected_path) = classify_target(&path, classification)?;
        let tab_index = match tab_indices.get(&directory) {
            Some(index) => *index,
            None => {
                let index = tabs.len();
                tab_indices.insert(directory.clone(), index);
                tabs.push(LocalWorkspaceTab {
                    directory,
                    selected_paths: Vec::new(),
                });
                index
            }
        };
        if let Some(selected_path) = selected_path {
            tabs[tab_index].selected_paths.push(selected_path);
        }
    }

    Ok(LocalWorkspaceRequest { tabs })
}

fn classify_target(
    path: &Path,
    classification: WorkspaceClassification,
) -> Result<(PathBuf, Option<PathBuf>), LocalRequestError> {
    match classification {
        WorkspaceClassification::CliPaths => {
            let metadata =
                std::fs::metadata(path).map_err(|source| LocalRequestError::PathUnavailable {
                    path: path.to_path_buf(),
                    source,
                })?;
            if metadata.is_dir() {
                ensure_directory_readable(path)?;
                Ok((path.to_path_buf(), None))
            } else if metadata.is_file() {
                let parent = parent_directory(path)?;
                ensure_directory_readable(&parent)?;
                Ok((parent, Some(path.to_path_buf())))
            } else {
                Err(LocalRequestError::UnsupportedPath {
                    path: path.to_path_buf(),
                })
            }
        }
        WorkspaceClassification::Folders => {
            let metadata =
                std::fs::metadata(path).map_err(|source| LocalRequestError::PathUnavailable {
                    path: path.to_path_buf(),
                    source,
                })?;
            if !metadata.is_dir() {
                return Err(LocalRequestError::UnsupportedPath {
                    path: path.to_path_buf(),
                });
            }
            ensure_directory_readable(path)?;
            Ok((path.to_path_buf(), None))
        }
        WorkspaceClassification::Items => {
            let metadata = std::fs::symlink_metadata(path).map_err(|source| {
                LocalRequestError::PathUnavailable {
                    path: path.to_path_buf(),
                    source,
                }
            })?;
            if !metadata.file_type().is_file()
                && !metadata.file_type().is_dir()
                && !metadata.file_type().is_symlink()
            {
                return Err(LocalRequestError::UnsupportedPath {
                    path: path.to_path_buf(),
                });
            }
            let parent = parent_directory(path)?;
            ensure_directory_readable(&parent)?;
            Ok((parent, Some(path.to_path_buf())))
        }
    }
}

pub(super) fn validate_path_batch_shape(paths: &[PathBuf]) -> Result<(), LocalRequestError> {
    if paths.is_empty() {
        return Err(LocalRequestError::EmptyBatch);
    }
    if paths.len() > MAX_ACTIVATION_TARGETS {
        return Err(LocalRequestError::TooManyTargets {
            count: paths.len(),
            maximum: MAX_ACTIVATION_TARGETS,
        });
    }
    let bytes = paths.iter().try_fold(0usize, |total, path| {
        total.checked_add(path.as_os_str().as_bytes().len()).ok_or(
            LocalRequestError::PathPayloadTooLarge {
                bytes: usize::MAX,
                maximum: MAX_ACTIVATION_PATH_BYTES,
            },
        )
    })?;
    if bytes > MAX_ACTIVATION_PATH_BYTES {
        return Err(LocalRequestError::PathPayloadTooLarge {
            bytes,
            maximum: MAX_ACTIVATION_PATH_BYTES,
        });
    }
    Ok(())
}

pub(super) fn validate_absolute_path(path: &Path) -> Result<(), LocalRequestError> {
    if path.is_absolute() {
        Ok(())
    } else {
        Err(LocalRequestError::RelativePath {
            path: path.to_path_buf(),
        })
    }
}

fn parent_directory(path: &Path) -> Result<PathBuf, LocalRequestError> {
    path.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| LocalRequestError::MissingParent {
            path: path.to_path_buf(),
        })
}

fn ensure_directory_readable(path: &Path) -> Result<(), LocalRequestError> {
    std::fs::read_dir(path)
        .map(drop)
        .map_err(|source| LocalRequestError::DirectoryUnreadable {
            path: path.to_path_buf(),
            source,
        })
}

pub(super) fn local_paths_from_uris(uris: &[String]) -> zbus::fdo::Result<Vec<PathBuf>> {
    if uris.is_empty() {
        return Err(fdo_request_error(LocalRequestError::EmptyBatch));
    }
    if uris.len() > MAX_ACTIVATION_TARGETS {
        return Err(fdo_request_error(LocalRequestError::TooManyTargets {
            count: uris.len(),
            maximum: MAX_ACTIVATION_TARGETS,
        }));
    }
    uris.iter().map(|uri| local_path_from_uri(uri)).collect()
}

pub(super) fn local_path_from_uri(uri: &str) -> zbus::fdo::Result<PathBuf> {
    validate_uri_percent_encoding(uri)?;
    let parsed = Url::parse(uri).map_err(|error| {
        fdo_request_error(LocalRequestError::InvalidUri {
            uri: uri.to_owned(),
            details: error.to_string(),
        })
    })?;
    if parsed.scheme() != "file" {
        return Err(fdo_request_error(LocalRequestError::UnsupportedUriScheme {
            scheme: parsed.scheme().to_owned(),
        }));
    }
    parsed.to_file_path().map_err(|()| {
        fdo_request_error(LocalRequestError::NonLocalFileUri {
            uri: uri.to_owned(),
        })
    })
}

fn validate_uri_percent_encoding(uri: &str) -> zbus::fdo::Result<()> {
    let bytes = uri.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let valid_escape = bytes
                .get(index + 1..index + 3)
                .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit));
            if !valid_escape {
                return Err(fdo_request_error(LocalRequestError::InvalidUri {
                    uri: uri.to_owned(),
                    details: "malformed percent encoding".to_owned(),
                }));
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    Ok(())
}
