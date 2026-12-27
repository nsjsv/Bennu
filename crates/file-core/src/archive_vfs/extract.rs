//! 把包内成员（文件，或者整个文件夹）解到真实目录。
//!
//! 一个包只起一次解压工具，先解进目标目录里自己的隐藏目录，全部解完再逐项改名放出来：正式名一出现就是完整
//! 的，解的时候不会跟着目标里已有的链接写到别处；失败、取消时用户的文件夹里什么也没多。

use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tokio::process::Command;

use super::tree::{ArchiveMemberTree, PickedMember};
use crate::archive_extraction::display_names::rename_to_display_names;
use crate::archive_extraction::links::{create_links_to_root, undo_rewritten_links};
use crate::archive_extraction::seven_zip::{extracting_command, run_seven_zip_extraction};
use crate::archive_extraction::{archive_extraction_format_for_path, tar::feed_tar};
use crate::archive_listing::{list_archive_members_with_format, ArchiveListingEntry};
use crate::ops::{move_to_available_name, refuse_without_space};
use crate::seven_zip_job::locate_seven_zip;
use crate::tar_job::extracting_tar_command;
use crate::tool_names::{argument_bytes, MOST_ARGUMENT_BYTES};
use crate::{
    ArchiveExtractionFormat, ArchivePassword, ArchiveProgress, FileError, FileOperationControls,
};

/// 批量提取请求：把包内虚拟路径成员解压到真实目标目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveMemberExtractionRequest {
    /// 包内成员的虚拟路径（可包含文件夹，文件夹递归）。
    pub sources: Vec<PathBuf>,
    /// 真实文件系统目标目录。
    pub destination: PathBuf,
    pub password: Option<ArchivePassword>,
}

impl ArchiveMemberExtractionRequest {
    pub fn new(sources: Vec<PathBuf>, destination: PathBuf) -> Self {
        Self {
            sources,
            destination,
            password: None,
        }
    }

    pub fn with_password(mut self, password: Option<ArchivePassword>) -> Self {
        self.password = password;
        self
    }
}

/// 批量提取包内成员到真实目录：文件夹连同里面的（空文件夹、链接也在内）保持结构；
/// 目标重名的按「名字 2」编号，绝不覆盖、也不并进已有的文件夹。
pub async fn extract_archive_members_with_controls_and_progress(
    request: ArchiveMemberExtractionRequest,
    mut controls: FileOperationControls,
    mut progress: impl FnMut(ArchiveProgress) + Send,
) -> Result<PathBuf, FileError> {
    controls.wait_until_running().await?;
    let destination = &request.destination;
    let create_failed = |source| FileError::CreateDirectory {
        path: destination.clone(),
        source,
    };
    tokio::fs::create_dir_all(destination)
        .await
        .map_err(create_failed)?;
    for group in group_sources_by_archive(&request.sources)? {
        let staging = tempfile::Builder::new()
            .prefix(".bennu-extract-")
            .tempdir_in(destination)
            .map_err(create_failed)?;
        let extracted = extract_group(
            &group,
            staging.path(),
            &request,
            &mut controls,
            &mut progress,
        )
        .await;
        let staging_path = staging.path().to_path_buf();
        let cleared = tokio::task::spawn_blocking(move || staging.close())
            .await
            .expect("删临时目录不会崩")
            .map_err(|source| FileError::Delete {
                path: staging_path,
                source,
            });
        extracted.and(cleared)?;
    }
    Ok(request.destination)
}

async fn extract_group(
    group: &SourceArchiveGroup,
    staging: &Path,
    request: &ArchiveMemberExtractionRequest,
    controls: &mut FileOperationControls,
    progress: &mut (impl FnMut(ArchiveProgress) + Send),
) -> Result<(), FileError> {
    let archive = super::temp_store::materialize_innermost_archive(
        &group.boundaries,
        controls.cancellation_token(),
    )
    .await?;
    let format = archive_extraction_format_for_path(&archive).ok_or(FileError::Unsupported(
        "archive format is not supported for member extraction",
    ))?;
    let members = list_archive_members_with_format(&archive, format).await?;
    let tree = ArchiveMemberTree::build(members.iter().cloned());
    let picked = picked_members(&tree, group)?;

    let total_files = picked.iter().map(|member| member.files).sum();
    let total_bytes = picked
        .iter()
        .fold(0_u64, |total, member| total.saturating_add(member.bytes));
    refuse_without_space(&request.destination, total_bytes)?;
    let runs = argument_batches(&picked);
    let mut progress_length = total_bytes;
    let mut files_before = 0;
    for (index, stored) in runs.iter().enumerate() {
        let mut files_in_run = 0;
        // 分几次解时，每次占一样长的一段进度。
        let mut report = |run: ArchiveProgress| {
            files_in_run = run.completed_entries;
            progress_length = runs.len() as u64 * run.total_bytes;
            progress(ArchiveProgress {
                completed_bytes: index as u64 * run.total_bytes + run.completed_bytes,
                total_bytes: progress_length,
                completed_entries: (files_before + files_in_run).min(total_files),
                total_entries: Some(total_files),
            });
        };
        match format {
            ArchiveExtractionFormat::Tar => {
                feed_tar(
                    &archive,
                    extracting_tar_command(staging),
                    stored,
                    controls,
                    &mut report,
                )
                .await?;
            }
            ArchiveExtractionFormat::Zip
            | ArchiveExtractionFormat::SevenZip
            | ArchiveExtractionFormat::Rar => {
                let password = request.password.as_ref();
                run_seven_zip_extraction(
                    seven_zip_command(&archive, stored, staging, password, &members).await?,
                    &archive,
                    password,
                    controls,
                    |sample| {
                        report(ArchiveProgress {
                            completed_bytes: sample.completed_bytes(total_bytes),
                            total_bytes,
                            completed_entries: sample.completed_items,
                            total_entries: None,
                        });
                    },
                )
                .await?;
            }
        }
        files_before += files_in_run;
    }
    // 小包 7z 一次进度也不报就做完了。
    progress(ArchiveProgress {
        completed_bytes: progress_length,
        total_bytes: progress_length,
        completed_entries: total_files,
        total_entries: Some(total_files),
    });

    let staging = staging.to_path_buf();
    let destination = request.destination.clone();
    tokio::task::spawn_blocking(move || {
        if format != ArchiveExtractionFormat::Tar {
            undo_rewritten_links(&staging, &members)?;
            create_links_to_root(&staging, &members)?;
        }
        rename_to_display_names(&staging, &members)?;
        picked
            .iter()
            .try_for_each(|member| place(&staging.join(&member.path), &destination, &archive))
    })
    .await
    .expect("放出来的步骤都返回错误，不会崩")
}

fn picked_members(
    tree: &ArchiveMemberTree,
    group: &SourceArchiveGroup,
) -> Result<Vec<PickedMember>, FileError> {
    let mut chosen = Vec::new();
    for source in &group.sources {
        let inner = source_relative_member(&group.boundaries, source);
        // 选的是压缩包自己：里面的每一项直接放进目标，不多套一层。
        if inner.as_os_str().is_empty() {
            chosen.extend(tree.root_names().map(PathBuf::from));
        } else {
            chosen.push(inner);
        }
    }
    let unique = chosen.iter().cloned().collect::<HashSet<_>>();
    let mut taken = HashSet::new();
    chosen
        .into_iter()
        // 装在别的选中项里的，跟着它一起出来。
        .filter(|inner| {
            !inner
                .ancestors()
                .skip(1)
                .any(|above| unique.contains(above))
        })
        .filter(|inner| taken.insert(inner.clone()))
        .map(|inner| {
            tree.pick(&inner).ok_or_else(|| FileError::Archive {
                path: group.boundaries[0].clone(),
                message: format!("archive member not found: {}", inner.display()),
            })
        })
        .collect()
}

/// 名字一条命令行放不下就分几次解。
fn argument_batches(picked: &[PickedMember]) -> Vec<Vec<OsString>> {
    let mut batches: Vec<Vec<OsString>> = Vec::new();
    let mut room = 0;
    for stored in picked.iter().flat_map(|member| &member.stored) {
        let stored = OsString::from_vec(stored.clone());
        let size = argument_bytes(&stored);
        if size > room {
            batches.push(Vec::new());
            room = MOST_ARGUMENT_BYTES;
        }
        room = room.saturating_sub(size);
        let batch = batches.last_mut().expect("刚建了一批");
        batch.push(stored);
    }
    batches
}

async fn seven_zip_command(
    archive: &Path,
    stored: &[OsString],
    staging: &Path,
    password: Option<&ArchivePassword>,
    members: &[ArchiveListingEntry],
) -> Result<Command, FileError> {
    let mut command = extracting_command(&locate_seven_zip()?, archive, staging, members).await?;
    // 没有密码时给空的 `-p`：7z 不会停下来问，直接报需要密码。
    command
        .arg(match password {
            Some(password) => format!("-p{}", password.as_str()),
            None => "-p".to_owned(),
        })
        .arg("--")
        .arg(archive)
        .args(stored);
    Ok(command)
}

/// 解好的一项放进目标目录。
fn place(staged: &Path, destination: &Path, archive: &Path) -> Result<(), FileError> {
    let metadata = staged
        .symlink_metadata()
        .map_err(|source| match source.kind() {
            // 名字不安全的成员解压工具跳过不解，也不算失败。
            io::ErrorKind::NotFound => FileError::Archive {
                path: archive.to_path_buf(),
                message: format!("{} was not extracted", staged.display()),
            },
            _ => FileError::Metadata {
                path: staged.to_path_buf(),
                source,
            },
        })?;
    let name = staged.file_name().expect("选中的成员都有名字");
    let mode = metadata.permissions().mode();
    // 挪一个只读的文件夹要改它的「..」，先给自己写权限，放好再还原。
    if metadata.is_dir() && mode & 0o200 == 0 {
        set_mode(staged, mode | 0o200)?;
        let placed = move_to_available_name(staged, destination, name)?;
        return set_mode(&placed, mode);
    }
    move_to_available_name(staged, destination, name).map(drop)
}

fn set_mode(directory: &Path, mode: u32) -> Result<(), FileError> {
    std::fs::set_permissions(directory, std::fs::Permissions::from_mode(mode)).map_err(|source| {
        FileError::Metadata {
            path: directory.to_path_buf(),
            source,
        }
    })
}

struct SourceArchiveGroup {
    boundaries: Vec<PathBuf>,
    sources: Vec<PathBuf>,
}

/// 按最内层归档边界分组，同一压缩包的多个成员只列一次成员表。
fn group_sources_by_archive(sources: &[PathBuf]) -> Result<Vec<SourceArchiveGroup>, FileError> {
    let mut groups: Vec<SourceArchiveGroup> = Vec::new();
    for source in sources {
        let resolved =
            super::resolve_archive_virtual_path(source).ok_or(FileError::InvalidInput {
                path: source.clone(),
                message: "source path is not inside an archive".to_owned(),
            })?;
        match groups
            .iter_mut()
            .find(|group| group.boundaries == resolved.boundaries)
        {
            Some(group) => group.sources.push(source.clone()),
            None => groups.push(SourceArchiveGroup {
                boundaries: resolved.boundaries,
                sources: vec![source.clone()],
            }),
        }
    }
    Ok(groups)
}

/// 成员相对于最内层归档的路径。
fn source_relative_member(boundaries: &[PathBuf], source: &Path) -> PathBuf {
    source
        .strip_prefix(boundaries.last().expect("boundaries never empty"))
        .expect("source shares the innermost boundary prefix")
        .to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_names_than_one_command_line_holds_are_split() {
        let name = |index: usize| format!("{index:0>1000}").into_bytes();
        let picked = [PickedMember {
            path: PathBuf::from("folder"),
            stored: (0..3000).map(name).collect(),
            files: 3000,
            bytes: 0,
        }];

        let batches = argument_batches(&picked);

        assert_eq!(batches.len(), 3);
        assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), 3000);
        for batch in batches {
            let bytes = batch.iter().map(|name| name.len()).sum::<usize>();
            assert!(bytes <= MOST_ARGUMENT_BYTES);
        }
        assert!(argument_batches(&[]).is_empty());
    }
}
