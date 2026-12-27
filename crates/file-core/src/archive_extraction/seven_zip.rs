//! zip / 7z / rar 整包解压：只走系统 7z。入队前的检查只列目录、最多试解一个
//! 文件；任务里只解一遍。整包 `7z t` 曾让一个 3 GB 的包被完整处理三遍。

use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use super::display_names::rename_to_display_names;
use super::links::{create_links_to_root, link_switch, undo_rewritten_links};
use super::{extraction_target, ArchiveExtractionRequest, ExtractionTarget};
use crate::archive_listing::{
    list_seven_zip_entries, listing_entries, preview_tool_access, unpacked_bytes,
    ArchiveListingEntry, SevenZipListedEntry,
};
use crate::seven_zip_job::{
    locate_seven_zip, run_seven_zip_job, seven_zip_failure, SevenZipJobFailure, SevenZipProgress,
};
use crate::{ArchivePassword, ArchiveProgress, FileError, FileOperationControls};

/// 入队前的密码检查。头部加密的包列目录时就会因为没密码或密码错而失败；
/// 只加密内容的包列得出来，再只试解代价最小的一个加密文件——错密码十几
/// 毫秒就以 "Wrong password?" 失败，对的密码只解这一个文件。
pub(super) async fn inspect_archive_with_seven_zip(
    archive: &Path,
    password: Option<&ArchivePassword>,
    cancel: CancellationToken,
) -> Result<(), FileError> {
    let entries = list_seven_zip_entries(archive, password, &cancel).await?;
    let Some(probe) = password_probe_entry(&entries) else {
        return Ok(());
    };
    let Some(password) = password else {
        return Err(FileError::ArchivePasswordRequired {
            path: archive.to_path_buf(),
        });
    };
    // -spd：文件名按字面匹配，不当通配符。
    let mut command = tool_confinement::file_operation_command(locate_seven_zip()?);
    command
        .arg("t")
        .arg("-y")
        .arg("-bd")
        .arg("-bsp0")
        .arg(format!("-p{}", password.as_str()))
        .arg("-spd")
        .arg("--")
        .arg(archive)
        .arg(std::ffi::OsStr::from_bytes(&probe.member.stored_path))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::select! {
        output = command.output() => output.map_err(|source| could_not_run(archive, &source))?,
        _ = cancel.cancelled() => return Err(FileError::Cancelled),
    };
    if output.status.success() {
        return Ok(());
    }
    Err(seven_zip_failure(
        archive,
        true,
        output.status,
        &output.stdout,
        &output.stderr,
    ))
}

pub(super) async fn extract_archive_with_seven_zip(
    request: &ArchiveExtractionRequest,
    mut controls: FileOperationControls,
    mut progress: impl FnMut(ArchiveProgress),
) -> Result<ExtractionTarget, FileError> {
    let program = locate_seven_zip()?;
    let entries = list_seven_zip_entries(
        &request.archive,
        request.password.as_ref(),
        &controls.cancellation_token(),
    )
    .await?;
    let total_entries = entries.len();
    let members = entries
        .into_iter()
        .map(|entry| entry.member)
        .collect::<Vec<_>>();
    let total_bytes = unpacked_bytes(&members);
    let target = extraction_target(request, Some(&members)).await?;
    let members = listing_entries(members);
    let extracted = run_seven_zip_extraction(
        seven_zip_extract_command(&program, request, &target, &members).await?,
        &request.archive,
        request.password.as_ref(),
        &mut controls,
        |sample| {
            progress(ArchiveProgress {
                completed_bytes: sample.completed_bytes(total_bytes),
                total_bytes,
                completed_entries: sample.completed_items.min(total_entries),
                total_entries: Some(total_entries),
            });
        },
    )
    .await;
    // 有一项坏了或者不安全，7z 跳过它、把剩下的解完才报错：解出来的那些链接、名字照样要改过来。
    let extracted = extracted.and_then(|()| create_links_to_root(target.directory(), &members));
    let restored = undo_rewritten_links(target.directory(), &members)
        .and_then(|()| rename_to_display_names(target.directory(), &members));
    extracted.and(restored)?;
    Ok(target)
}

pub(crate) async fn run_seven_zip_extraction(
    command: Command,
    archive: &Path,
    password: Option<&ArchivePassword>,
    controls: &mut FileOperationControls,
    on_progress: impl FnMut(SevenZipProgress),
) -> Result<(), FileError> {
    run_seven_zip_job(command, Stdio::null(), controls, on_progress)
        .await
        .map_err(|failure| match failure {
            SevenZipJobFailure::Interrupted(error) => error,
            SevenZipJobFailure::Spawn(source) => could_not_run(archive, &source),
            SevenZipJobFailure::Exited { status, stderr } => {
                seven_zip_failure(archive, password.is_some(), status, &[], &stderr)
            }
        })
}

/// 试解代价最小的加密文件。solid block 里的文件只能从块头按顺序解，
/// 代价是块内它以及它之前所有文件的大小；没有块信息（zip、rar 等）时只算它自己。
fn password_probe_entry(entries: &[SevenZipListedEntry]) -> Option<&SevenZipListedEntry> {
    let mut block_bytes = std::collections::HashMap::<u64, u64>::new();
    entries
        .iter()
        .filter(|entry| !entry.is_directory())
        .map(|entry| {
            let cost = match entry.block {
                Some(block) => {
                    let bytes = block_bytes.entry(block).or_default();
                    *bytes = bytes.saturating_add(entry.member.len);
                    *bytes
                }
                None => entry.member.len,
            };
            (entry, cost)
        })
        .filter(|(entry, _)| entry.encrypted)
        .min_by_key(|(_, cost)| *cost)
        .map(|(entry, _)| entry)
}

async fn seven_zip_extract_command(
    program: &Path,
    request: &ArchiveExtractionRequest,
    target: &ExtractionTarget,
    members: &[ArchiveListingEntry],
) -> Result<Command, FileError> {
    let mut command =
        extracting_command(program, &request.archive, target.directory(), members).await?;
    if let ExtractionTarget::BesideArchive { .. } = target {
        // 解进已有的文件夹时，遇到同名文件给解出来的那个改名（`a_1.jpg`），原有的不动。
        command.arg("-aou");
    }
    if let Some(password) = &request.password {
        command.arg(format!("-p{}", password.as_str()));
    }
    command.arg("--").arg(&request.archive);
    Ok(command)
}

/// 解进 `into`，也只读得到这个包、只写得进 `into`：包是别人给的，解压程序有漏洞也写不到别处。
///
/// 名字里的 `*` 都按字面用：在 `into` 里起，不用 `-o` 说（7z 会把那里面的 `*` 换成包名）；`-spd` 管包的路径
/// 和成员名，不当通配符。
pub(crate) async fn extracting_command(
    program: &Path,
    archive: &Path,
    into: &Path,
    members: &[ArchiveListingEntry],
) -> Result<Command, FileError> {
    let link_switch = link_switch(program, members)
        .await
        .map_err(|source| could_not_run(archive, &source))?;
    let mut command =
        tool_confinement::command(program, &preview_tool_access(archive).and_writing(into));
    command
        .current_dir(into)
        .args(["x", "-y", "-bsp1", "-bso0", "-spd"])
        .args(link_switch);
    Ok(command)
}

fn could_not_run(archive: &Path, source: &std::io::Error) -> FileError {
    FileError::Archive {
        path: archive.to_path_buf(),
        message: format!("could not run 7z: {source}"),
    }
}

#[cfg(test)]
mod tests;
