use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use futures_util::future::join_all;

use crate::entry_naming::{entry_name_candidates, EntryNameKind};
use crate::ops::run_blocking;
use crate::{FileError, TransferConflictStrategy, TransferRequest};

/// 分几段同时看：本地盘上一段就够快，网络盘上每问一次都要等，得几路一起问。
const TRANSFER_CONFLICT_METADATA_CONCURRENCY: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferConflictCheck {
    pub source: PathBuf,
    pub target: PathBuf,
}

impl TransferConflictCheck {
    pub fn new(source: PathBuf, target: PathBuf) -> Self {
        Self { source, target }
    }
}

#[derive(Debug, Clone)]
pub struct TransferConflictMetadata {
    pub is_directory: bool,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone)]
pub struct TransferConflictItem {
    pub source: PathBuf,
    pub target: PathBuf,
    pub source_metadata: TransferConflictMetadata,
    pub target_metadata: TransferConflictMetadata,
}

impl TransferConflictItem {
    pub fn can_merge(&self) -> bool {
        self.source_metadata.is_directory && self.target_metadata.is_directory
    }
}

/// 读不到某一项源或目标的信息时返回错误：那一项是否冲突无从判断，不能当作没有冲突放行。
/// 多项失败时按输入顺序返回第一个。
pub async fn check_transfer_conflicts(
    transfers: Vec<TransferConflictCheck>,
) -> Result<Vec<TransferConflictItem>, FileError> {
    let stretch = transfers
        .len()
        .div_ceil(TRANSFER_CONFLICT_METADATA_CONCURRENCY)
        .max(1);
    // 每段一个线程从头看到尾：一项一趟线程池的话，1 万个文件光来回换线程就要一百多毫秒。
    let checked = join_all(transfers.chunks(stretch).map(|stretch| {
        let stretch = stretch.to_vec();
        run_blocking(move || {
            stretch
                .into_iter()
                .filter_map(|transfer| transfer_conflict(transfer).transpose())
                .collect::<Result<Vec<_>, _>>()
        })
    }))
    .await;
    let mut conflicts = Vec::new();
    for stretch in checked {
        conflicts.extend(stretch?);
    }
    Ok(conflicts)
}

pub async fn is_transfer_target_available(path: impl AsRef<Path>) -> Result<bool, FileError> {
    let path = path.as_ref().to_path_buf();
    run_blocking(move || {
        transfer_target_metadata_if_exists(&path)
            .map(|metadata| metadata.is_none())
            .map_err(|source| FileError::Metadata { path, source })
    })
    .await
}

pub(crate) fn transfer_target_metadata_if_exists(
    path: &Path,
) -> io::Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// "保留两者"的目标选择：从请求的名字开始沿共享候选序列找第一个未被占用的路径。
/// 这里只是选候选，调用方随后用不覆盖的原语落名，期间被抢占时由各自协议重选；
/// 读不到某个候选的信息时不能当作可用，否则会把读失败的位置当成空位。
pub(crate) async fn first_available_entry_path(
    requested: &Path,
    kind: EntryNameKind,
) -> Result<PathBuf, FileError> {
    let requested = requested.to_path_buf();
    run_blocking(move || first_available_entry_path_blocking(&requested, kind)).await
}

pub(crate) fn first_available_entry_path_blocking(
    requested: &Path,
    kind: EntryNameKind,
) -> Result<PathBuf, FileError> {
    let (parent, name) = entry_parent_and_name(requested)?;
    for candidate in entry_name_candidates(&name, kind) {
        let path = parent.join(candidate);
        match std::fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(path),
            Err(source) => return Err(FileError::Metadata { path, source }),
        }
    }
    Err(FileError::EntryNameCandidatesExhausted {
        directory: parent,
        base: name,
    })
}

/// 目标不存在就没有冲突。源不存在也没有冲突要问：传输执行时会报源不存在。
fn transfer_conflict(
    transfer: TransferConflictCheck,
) -> Result<Option<TransferConflictItem>, FileError> {
    let metadata_if_exists = |path: &Path| {
        transfer_target_metadata_if_exists(path).map_err(|source| FileError::Metadata {
            path: path.to_path_buf(),
            source,
        })
    };
    let Some(source_metadata) = metadata_if_exists(&transfer.source)? else {
        return Ok(None);
    };
    let Some(target_metadata) = metadata_if_exists(&transfer.target)? else {
        return Ok(None);
    };

    Ok(Some(TransferConflictItem {
        source: transfer.source,
        target: transfer.target,
        source_metadata: transfer_conflict_metadata(source_metadata),
        target_metadata: transfer_conflict_metadata(target_metadata),
    }))
}

fn transfer_conflict_metadata(metadata: std::fs::Metadata) -> TransferConflictMetadata {
    TransferConflictMetadata {
        is_directory: metadata.is_dir(),
        len: metadata.len(),
        modified: metadata.modified().ok(),
    }
}

/// 一批传输里「保留两者」的项先各自定下名字：从请求的名字起，跳过盘上已有的和这一批里排在前面的项
/// 要用的。各项是同时放的：不先定好，两项想要同一个名字时就看谁先改名，输的那个白白失败（它可能是
/// 「撞名就报错」的那项）；目标文件夹里的占位行也得一开始就知道东西会叫什么。
/// 其它冲突答案的项照原样返回。定下的名字到放的时候被别人占了，放的时候照常换下一个。
pub async fn claim_keep_both_targets(
    requests: &[TransferRequest],
) -> Result<Vec<PathBuf>, FileError> {
    let requests = requests.to_vec();
    crate::ops::run_blocking(move || {
        let mut claimed = HashSet::new();
        Ok(requests
            .into_iter()
            .map(|request| {
                let target = match request.conflict_strategy {
                    TransferConflictStrategy::KeepBoth => {
                        first_unclaimed_target(&request, &claimed).unwrap_or(request.target)
                    }
                    _ => request.target,
                };
                claimed.insert(target.clone());
                target
            })
            .collect())
    })
    .await
}

/// 数不出候选（源读不了、名字用尽）时为 `None`：交给放的时候按原来的名字处理、报错。
fn first_unclaimed_target(
    request: &TransferRequest,
    claimed: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    let kind = EntryNameKind::of_metadata(&std::fs::symlink_metadata(&request.source).ok()?);
    let (parent, name) = entry_parent_and_name(&request.target).ok()?;
    entry_name_candidates(&name, kind)
        .map(|candidate| parent.join(candidate))
        // 读不到信息的位置不当空位。
        .find(|path| {
            !claimed.contains(path)
                && matches!(
                    std::fs::symlink_metadata(path),
                    Err(error) if error.kind() == io::ErrorKind::NotFound
                )
        })
}

fn entry_parent_and_name(path: &Path) -> Result<(PathBuf, OsString), FileError> {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => Ok((parent.to_path_buf(), name.to_os_string())),
        _ => Err(FileError::InvalidInput {
            path: path.to_path_buf(),
            message: "target path has no file name".to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 「保留两者」的项先定名：跳过盘上已有的，也跳过这一批里排在前面的项要用的；
    /// 文件夹不拆扩展名；别的冲突答案照原样。
    #[tokio::test]
    async fn keep_both_items_claim_distinct_free_names_up_front() {
        let directory = tempfile::tempdir().unwrap();
        let (sources, target) = (directory.path().join("s"), directory.path().join("t"));
        for folder in ["s/1", "s/2", "s/3", "s/4", "s/photos.2024", "t/photos.2024"] {
            std::fs::create_dir_all(directory.path().join(folder)).unwrap();
        }
        for file in [
            "s/1/a.txt",
            "s/2/a.txt",
            "s/3/b.txt",
            "s/4/b.txt",
            "t/a.txt",
        ] {
            std::fs::write(directory.path().join(file), b"x").unwrap();
        }
        let request = |source: PathBuf, name: &str, strategy| TransferRequest {
            source,
            target: target.join(name),
            operation: crate::TransferOperation::Copy,
            conflict_strategy: strategy,
        };
        let requests = [
            request(
                sources.join("1/a.txt"),
                "a.txt",
                TransferConflictStrategy::KeepBoth,
            ),
            request(
                sources.join("2/a.txt"),
                "a.txt",
                TransferConflictStrategy::KeepBoth,
            ),
            request(
                sources.join("3/b.txt"),
                "b.txt",
                TransferConflictStrategy::Fail,
            ),
            request(
                sources.join("4/b.txt"),
                "b.txt",
                TransferConflictStrategy::KeepBoth,
            ),
            request(
                sources.join("photos.2024"),
                "photos.2024",
                TransferConflictStrategy::KeepBoth,
            ),
        ];

        let claimed = claim_keep_both_targets(&requests).await.unwrap();

        assert_eq!(
            claimed,
            ["a 2.txt", "a 3.txt", "b.txt", "b 2.txt", "photos.2024 2"]
                .map(|name| target.join(name))
        );
    }

    /// 分几段同时看，答案照样按原来的先后；几段里都有读不了的，报排在最前面的那个。
    #[tokio::test]
    async fn conflicts_and_errors_come_in_the_order_they_were_given() {
        let directory = tempfile::tempdir().unwrap();
        let (source, target) = (directory.path().join("from"), directory.path().join("to"));
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&target).unwrap();
        let check = |name: &str| TransferConflictCheck::new(source.join(name), target.join(name));
        let names: Vec<_> = (0..100).map(|number| format!("{number}")).collect();
        for (number, name) in names.iter().enumerate() {
            std::fs::write(source.join(name), b"new").unwrap();
            if number % 3 == 0 {
                std::fs::write(target.join(name), b"old").unwrap();
            }
        }
        let mut checks: Vec<_> = names.iter().map(|name| check(name)).collect();

        let conflicts = check_transfer_conflicts(checks.clone()).await.unwrap();
        let found: Vec<_> = conflicts.into_iter().map(|item| item.source).collect();
        let taken: Vec<_> = names
            .iter()
            .step_by(3)
            .map(|name| source.join(name))
            .collect();
        assert_eq!(found, taken);

        // 把文件当文件夹走进去：读不了，不是「没有」。
        for number in [90, 40, 70] {
            checks[number].target = source.join("0").join(&names[number]);
        }
        let error = check_transfer_conflicts(checks).await.unwrap_err();
        let first = source.join("0").join("40");
        assert!(
            matches!(error, FileError::Metadata { ref path, .. } if *path == first),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn first_available_path_numbers_files_before_the_extension() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("a.txt"), b"taken").unwrap();
        std::fs::write(directory.path().join("a 2.txt"), b"taken").unwrap();

        let path = first_available_entry_path(&directory.path().join("a.txt"), EntryNameKind::File)
            .await
            .unwrap();

        assert_eq!(path, directory.path().join("a 3.txt"));
    }

    #[tokio::test]
    async fn first_available_path_numbers_directories_after_the_whole_name() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir(directory.path().join("photos.2024")).unwrap();

        let path = first_available_entry_path(
            &directory.path().join("photos.2024"),
            EntryNameKind::Directory,
        )
        .await
        .unwrap();

        assert_eq!(path, directory.path().join("photos.2024 2"));
    }

    #[tokio::test]
    async fn unreadable_candidates_are_errors_not_free_names() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("file.txt");
        std::fs::write(&file, b"not a directory").unwrap();

        let outcome = first_available_entry_path(&file.join("child"), EntryNameKind::File).await;

        assert!(matches!(outcome, Err(FileError::Metadata { .. })));
    }

    #[tokio::test]
    async fn exhausted_candidates_are_errors_not_the_conflicting_name() {
        let directory = tempfile::tempdir().unwrap();
        for name in entry_name_candidates(std::ffi::OsStr::new("a.txt"), EntryNameKind::File) {
            std::fs::write(directory.path().join(name), b"taken").unwrap();
        }

        let outcome =
            first_available_entry_path(&directory.path().join("a.txt"), EntryNameKind::File).await;

        assert!(matches!(
            outcome,
            Err(FileError::EntryNameCandidatesExhausted { .. })
        ));
    }
}
