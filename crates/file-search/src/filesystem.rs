use std::ffi::OsStr;
use std::fs::{self, Metadata, ReadDir};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use tokio_util::sync::CancellationToken;

use crate::config::{SearchExcludeRules, SearchTraversalDecision};
use crate::error::{SearchError, SearchResult};
use crate::model::SearchFileKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraversalDepth {
    DirectChildren,
    Recursive,
}

#[derive(Debug)]
pub struct FilesystemEntry {
    path: PathBuf,
    metadata: Metadata,
    kind: SearchFileKind,
}

#[derive(Debug)]
pub enum FilesystemObservation<T> {
    Complete(T),
    Inaccessible { scope: PathBuf },
    Missing { scope: PathBuf },
    PolicyExcluded { scope: PathBuf },
    DelegatedToNestedRoot { scope: PathBuf },
}

#[derive(Debug)]
pub enum TraversalEvent {
    Entry(FilesystemEntry),
    Observation(FilesystemObservation<PathBuf>),
}

impl FilesystemEntry {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    pub fn kind(&self) -> SearchFileKind {
        self.kind
    }
}

#[derive(Debug, Clone)]
pub struct LocalFilesystemBoundary {
    root: PathBuf,
    root_device: u64,
    rules: SearchExcludeRules,
}

impl LocalFilesystemBoundary {
    #[cfg(test)]
    pub fn open(root: &Path, rules: &SearchExcludeRules) -> SearchResult<Self> {
        match Self::observe(root, rules)? {
            FilesystemObservation::Complete(boundary) => Ok(boundary),
            FilesystemObservation::Inaccessible { scope } => Err(SearchError::Inaccessible {
                path: scope,
                source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            }),
            FilesystemObservation::Missing { scope } => Err(io_error(
                &scope,
                std::io::Error::from(std::io::ErrorKind::NotFound),
            )),
            FilesystemObservation::PolicyExcluded { scope } => Err(io_error(
                &scope,
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "search root is excluded by filesystem policy",
                ),
            )),
            FilesystemObservation::DelegatedToNestedRoot { scope } => Err(io_error(
                &scope,
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "search root is owned by another configured root",
                ),
            )),
        }
    }

    pub fn observe(
        root: &Path,
        rules: &SearchExcludeRules,
    ) -> SearchResult<FilesystemObservation<Self>> {
        let metadata = match fs::symlink_metadata(root) {
            Ok(metadata) => metadata,
            Err(source) => return Ok(classify_path_error(root, source)),
        };
        if entry_kind(&metadata) != SearchFileKind::Directory {
            return Err(io_error(
                root,
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "search root must be a directory and cannot be a symlink",
                ),
            ));
        }

        Ok(FilesystemObservation::Complete(Self {
            root: root.to_path_buf(),
            root_device: metadata.dev(),
            rules: rules.clone(),
        }))
    }

    pub fn inspect_path(
        &self,
        path: &Path,
    ) -> SearchResult<FilesystemObservation<FilesystemEntry>> {
        let Some(relative_path) = safe_relative_path(path, &self.root) else {
            return Ok(FilesystemObservation::PolicyExcluded {
                scope: path.to_path_buf(),
            });
        };

        if relative_path.as_os_str().is_empty() {
            let metadata = match fs::symlink_metadata(path) {
                Ok(metadata) => metadata,
                Err(source) => return Ok(classify_path_error(path, source)),
            };
            return Ok(FilesystemObservation::Complete(FilesystemEntry {
                path: path.to_path_buf(),
                kind: entry_kind(&metadata),
                metadata,
            }));
        }

        let mut current_path = self.root.clone();
        let component_count = relative_path.components().count();
        for (index, component) in relative_path.components().enumerate() {
            let Component::Normal(name) = component else {
                return Ok(FilesystemObservation::PolicyExcluded {
                    scope: path.to_path_buf(),
                });
            };
            current_path.push(name);

            let metadata = match fs::symlink_metadata(&current_path) {
                Ok(metadata) => metadata,
                Err(source) => return Ok(classify_path_error(&current_path, source)),
            };
            let kind = entry_kind(&metadata);
            let is_target = index + 1 == component_count;
            let traversal_decision = self.entry_traversal_decision(&current_path, kind);
            if is_target {
                match traversal_decision {
                    SearchTraversalDecision::Excluded => {
                        return Ok(FilesystemObservation::PolicyExcluded {
                            scope: current_path,
                        })
                    }
                    SearchTraversalDecision::DelegatedToNestedRoot => {
                        return Ok(FilesystemObservation::DelegatedToNestedRoot {
                            scope: current_path,
                        })
                    }
                    SearchTraversalDecision::Included => {}
                }
                if kind != SearchFileKind::File && kind != SearchFileKind::Directory {
                    return Ok(FilesystemObservation::PolicyExcluded {
                        scope: current_path,
                    });
                }
                return Ok(FilesystemObservation::Complete(FilesystemEntry {
                    path: current_path,
                    metadata,
                    kind,
                }));
            }

            if kind != SearchFileKind::Directory {
                return Ok(FilesystemObservation::PolicyExcluded {
                    scope: current_path,
                });
            }
            match traversal_decision {
                SearchTraversalDecision::Excluded => {
                    return Ok(FilesystemObservation::PolicyExcluded {
                        scope: current_path,
                    })
                }
                SearchTraversalDecision::DelegatedToNestedRoot => {
                    return Ok(FilesystemObservation::DelegatedToNestedRoot {
                        scope: current_path,
                    })
                }
                SearchTraversalDecision::Included if metadata.dev() != self.root_device => {
                    return Ok(FilesystemObservation::PolicyExcluded {
                        scope: current_path,
                    })
                }
                SearchTraversalDecision::Included => {}
            }
        }

        Ok(FilesystemObservation::PolicyExcluded {
            scope: path.to_path_buf(),
        })
    }

    pub fn walk_root(
        &self,
        depth: TraversalDepth,
        cancellation: &CancellationToken,
    ) -> SearchResult<FilesystemObservation<LocalTreeWalker>> {
        ensure_not_cancelled(cancellation)?;
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(source) => return Ok(classify_path_error(&self.root, source)),
        };
        Ok(FilesystemObservation::Complete(LocalTreeWalker::new(
            self.clone(),
            depth,
            cancellation.clone(),
            vec![OpenDirectory {
                path: self.root.clone(),
                entries,
                observation_complete: true,
            }],
        )))
    }

    pub fn walk_directory(
        &self,
        directory: &Path,
        depth: TraversalDepth,
        cancellation: &CancellationToken,
    ) -> SearchResult<FilesystemObservation<LocalTreeWalker>> {
        if directory == self.root {
            return self.walk_root(depth, cancellation);
        }

        ensure_not_cancelled(cancellation)?;
        let entry = match self.inspect_path(directory)? {
            FilesystemObservation::Complete(entry) => entry,
            FilesystemObservation::Inaccessible { scope } => {
                return Ok(FilesystemObservation::Inaccessible { scope })
            }
            FilesystemObservation::Missing { scope } => {
                return Ok(FilesystemObservation::Missing { scope })
            }
            FilesystemObservation::PolicyExcluded { scope } => {
                return Ok(FilesystemObservation::PolicyExcluded { scope })
            }
            FilesystemObservation::DelegatedToNestedRoot { scope } => {
                return Ok(FilesystemObservation::DelegatedToNestedRoot { scope })
            }
        };
        if entry.kind != SearchFileKind::Directory || entry.metadata.dev() != self.root_device {
            return Ok(FilesystemObservation::PolicyExcluded {
                scope: directory.to_path_buf(),
            });
        }

        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(source) => return Ok(classify_path_error(directory, source)),
        };
        Ok(FilesystemObservation::Complete(LocalTreeWalker::new(
            self.clone(),
            depth,
            cancellation.clone(),
            vec![OpenDirectory {
                path: directory.to_path_buf(),
                entries,
                observation_complete: true,
            }],
        )))
    }

    fn entry_traversal_decision(
        &self,
        path: &Path,
        kind: SearchFileKind,
    ) -> SearchTraversalDecision {
        if kind == SearchFileKind::Directory {
            self.rules.directory_traversal_decision(&self.root, path)
        } else {
            self.rules.traversal_decision(&self.root, path)
        }
    }
}

pub fn observe_path(path: &Path) -> FilesystemObservation<FilesystemEntry> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => FilesystemObservation::Complete(FilesystemEntry {
            path: path.to_path_buf(),
            kind: entry_kind(&metadata),
            metadata,
        }),
        Err(source) => classify_path_error(path, source),
    }
}

pub struct LocalTreeWalker {
    boundary: LocalFilesystemBoundary,
    depth: TraversalDepth,
    cancellation: CancellationToken,
    directories: Vec<OpenDirectory>,
    pending_event: Option<TraversalEvent>,
}

struct OpenDirectory {
    path: PathBuf,
    entries: ReadDir,
    observation_complete: bool,
}

impl LocalTreeWalker {
    fn new(
        boundary: LocalFilesystemBoundary,
        depth: TraversalDepth,
        cancellation: CancellationToken,
        directories: Vec<OpenDirectory>,
    ) -> Self {
        Self {
            boundary,
            depth,
            cancellation,
            directories,
            pending_event: None,
        }
    }

    pub fn next_event(&mut self) -> SearchResult<Option<TraversalEvent>> {
        self.next_event_keeping(|_| true)
    }

    /// 和 `next_event` 一样，只是名字通不过 `keeps_file` 的非目录条目直接跳过、不看磁盘：读目录时内核
    /// 已经给了类型（d_type），按名字找时一棵树里绝大多数文件到这一步就够了，不用每个都 stat。
    /// 目录照旧都交出来（要往下走）。
    pub fn next_event_keeping(
        &mut self,
        mut keeps_file: impl FnMut(&OsStr) -> bool,
    ) -> SearchResult<Option<TraversalEvent>> {
        if let Some(pending_event) = self.pending_event.take() {
            return Ok(Some(pending_event));
        }
        loop {
            ensure_not_cancelled(&self.cancellation)?;
            let (directory_path, next_entry) = match self.directories.last_mut() {
                Some(directory) => (directory.path.clone(), directory.entries.next()),
                None => return Ok(None),
            };
            let Some(entry) = next_entry else {
                let directory = self
                    .directories
                    .pop()
                    .expect("directory stack is not empty");
                if directory.observation_complete {
                    return Ok(Some(TraversalEvent::Observation(
                        FilesystemObservation::Complete(directory.path),
                    )));
                }
                continue;
            };
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    if let Some(directory) = self.directories.last_mut() {
                        directory.observation_complete = false;
                    }
                    // ReadDir 条目不携带可靠的子路径，只能保守保护整个所在目录。
                    return Ok(Some(TraversalEvent::Observation(
                        FilesystemObservation::Inaccessible {
                            scope: directory_path,
                        },
                    )));
                }
            };

            if entry.file_type().is_ok_and(|file_type| !file_type.is_dir())
                && !keeps_file(&entry.file_name())
            {
                continue;
            }
            ensure_not_cancelled(&self.cancellation)?;
            let path = entry.path();
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(source) => {
                    return Ok(Some(TraversalEvent::Observation(classify_path_error(
                        &path, source,
                    ))));
                }
            };
            let kind = entry_kind(&metadata);
            match self.boundary.entry_traversal_decision(&path, kind) {
                SearchTraversalDecision::Excluded => {
                    return Ok(Some(TraversalEvent::Observation(
                        FilesystemObservation::PolicyExcluded { scope: path },
                    )))
                }
                SearchTraversalDecision::DelegatedToNestedRoot => {
                    return Ok(Some(TraversalEvent::Observation(
                        FilesystemObservation::DelegatedToNestedRoot { scope: path },
                    )))
                }
                SearchTraversalDecision::Included => {}
            }

            if can_descend(kind, metadata.dev(), self.boundary.root_device, self.depth) {
                match fs::read_dir(&path) {
                    Ok(entries) => self.directories.push(OpenDirectory {
                        path: path.clone(),
                        entries,
                        observation_complete: true,
                    }),
                    Err(source) => {
                        self.pending_event = Some(TraversalEvent::Entry(FilesystemEntry {
                            path: path.clone(),
                            metadata,
                            kind,
                        }));
                        return Ok(Some(TraversalEvent::Observation(classify_path_error(
                            &path, source,
                        ))));
                    }
                }
            } else if self.depth == TraversalDepth::Recursive && kind != SearchFileKind::File {
                self.pending_event = Some(TraversalEvent::Entry(FilesystemEntry {
                    path: path.clone(),
                    metadata,
                    kind,
                }));
                return Ok(Some(TraversalEvent::Observation(
                    FilesystemObservation::PolicyExcluded { scope: path },
                )));
            }

            return Ok(Some(TraversalEvent::Entry(FilesystemEntry {
                path,
                metadata,
                kind,
            })));
        }
    }
}

pub fn ensure_not_cancelled(cancellation: &CancellationToken) -> SearchResult<()> {
    if cancellation.is_cancelled() {
        Err(SearchError::Cancelled)
    } else {
        Ok(())
    }
}

pub fn display_name(path: &Path) -> String {
    path.file_name()
        .and_then(OsStr::to_str)
        .map(str::to_owned)
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

pub fn file_time_ms(time: Option<SystemTime>) -> Option<i64> {
    time.and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
}

fn entry_kind(metadata: &Metadata) -> SearchFileKind {
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        SearchFileKind::Symlink
    } else if file_type.is_dir() {
        SearchFileKind::Directory
    } else if file_type.is_file() {
        SearchFileKind::File
    } else {
        SearchFileKind::Other
    }
}

fn can_descend(
    kind: SearchFileKind,
    entry_device: u64,
    root_device: u64,
    depth: TraversalDepth,
) -> bool {
    kind == SearchFileKind::Directory
        && entry_device == root_device
        && depth == TraversalDepth::Recursive
}

fn safe_relative_path<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    let relative_path = path.strip_prefix(root).ok()?;
    relative_path
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
        .then_some(relative_path)
}

fn io_error(path: &Path, source: std::io::Error) -> SearchError {
    SearchError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// 一个路径读不了只关它自己：确认不在了才是 `Missing`，别的错误（没权限、路径太长、读盘出错……）
/// 都是看不到，按 `Inaccessible` 保留已有的行。不让一个坏路径中止整次扫描。
fn classify_path_error<T>(scope: &Path, source: std::io::Error) -> FilesystemObservation<T> {
    let scope = scope.to_path_buf();
    match source.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => {
            FilesystemObservation::Missing { scope }
        }
        _ => FilesystemObservation::Inaccessible { scope },
    }
}

#[cfg(test)]
mod tests;
