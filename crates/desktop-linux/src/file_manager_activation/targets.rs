//! 别的程序让我们打开的路径：地址解成路径，分清是文件夹还是文件，坏的不收。

use std::collections::{HashMap, HashSet};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use url::Url;

use super::{fdo_request_error, LocalRequestError, LocalWorkspaceRequest, LocalWorkspaceTab};

pub(super) const MAX_ACTIVATION_TARGETS: usize = 256;
pub(super) const MAX_ACTIVATION_PATH_BYTES: usize = 1024 * 1024;

/// 断着的网络盘上看一眼路径要等到连上为止，在那之前窗口开不出来，别的程序叫它也没反应。本机的不用一毫秒，
/// 睡着的硬盘几秒：过了这么久不答就先开。
pub const DISK_ANSWERS_WITHIN: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy)]
pub(super) enum WorkspaceClassification {
    CliPaths,
    Folders,
    Items,
}

/// 要开的一个文件夹，和里面要选中的那一个。
type Target = (PathBuf, Option<PathBuf>);

pub(super) fn classify_workspace(
    paths: Vec<PathBuf>,
    classification: WorkspaceClassification,
) -> Result<LocalWorkspaceRequest, LocalRequestError> {
    for path in &paths {
        validate_absolute_path(path)?;
    }
    let mut seen = HashSet::new();
    let paths: Vec<PathBuf> = paths
        .into_iter()
        .filter(|path| seen.insert(path.clone()))
        .collect();
    let asked = paths.clone();
    let looked_at = answer_in_time(DISK_ANSWERS_WITHIN, move || {
        let targets = asked
            .iter()
            .map(|path| classify_target(path, classification));
        targets.collect::<Result<Vec<Target>, _>>()
    });
    match looked_at {
        Some(targets) => Ok(workspace_of(targets?)),
        None => workspace_by_name(&paths, classification),
    }
}

/// 看不了的时候：给的当文件夹打开（其实是文件的，读的时候会退到上一级选中它），要选中的在上一级里选中。
pub(super) fn workspace_by_name(
    paths: &[PathBuf],
    classification: WorkspaceClassification,
) -> Result<LocalWorkspaceRequest, LocalRequestError> {
    let targets = paths.iter().map(|path| match classification {
        WorkspaceClassification::CliPaths | WorkspaceClassification::Folders => {
            Ok((path.clone(), None))
        }
        WorkspaceClassification::Items => Ok((parent_directory(path)?, Some(path.clone()))),
    });
    targets.collect::<Result<_, _>>().map(workspace_of)
}

/// 在另一个线程上看，`limit` 之内没看完是 `None`：那个线程留着，等盘答了自己结束。
pub(super) fn answer_in_time<T: Send + 'static>(
    limit: Duration,
    look: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (answer, answered) = mpsc::channel();
    let looking = thread::spawn(move || {
        // 答得太晚，那边不等了。
        let _ = answer.send(look());
    });
    match answered.recv_timeout(limit) {
        Ok(found) => {
            // 从终端启动的随后要 fork，那时只能有一个线程。
            looking.join().expect("答完就结束");
            Some(found)
        }
        Err(RecvTimeoutError::Timeout) => None,
        Err(RecvTimeoutError::Disconnected) => panic!("看路径不会崩"),
    }
}

/// 同一个文件夹只开一个标签。
fn workspace_of(targets: Vec<Target>) -> LocalWorkspaceRequest {
    let mut tabs = Vec::<LocalWorkspaceTab>::new();
    let mut tab_indices = HashMap::<PathBuf, usize>::new();
    for (directory, selected_path) in targets {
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
    LocalWorkspaceRequest { tabs }
}

fn classify_target(
    path: &Path,
    classification: WorkspaceClassification,
) -> Result<Target, LocalRequestError> {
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
