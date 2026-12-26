//! 检查压缩包有没有损坏：完整读一遍，什么都不写。zip / 7z / rar 等交给 `7z t`（逐个文件解码、
//! 核对 CRC），tar 一类交给 `tar -t`（把整个流读完，gzip / xz / zstd / bzip2 沿路核对校验和）。
//! 只读，所以 7z 和解压预览一样跑在只读得到这个包（和它的分卷）的沙盒里。

use std::path::PathBuf;
use std::process::Stdio;

use crate::archive_extraction::{reject_tar_password, tar::feed_tar};
use crate::archive_listing::{list_seven_zip_entries, preview_tool_access};
use crate::seven_zip_job::{
    locate_seven_zip, run_seven_zip_job, seven_zip_failure, SevenZipJobFailure,
};
use crate::tar_job::checking_tar_command;
use crate::{
    archive_extraction_format_for_path, ArchiveExtractionFormat, ArchivePassword, ArchiveProgress,
    FileError, FileOperationControls,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveCheckRequest {
    pub archive: PathBuf,
    pub password: Option<ArchivePassword>,
}

/// 好包返回 `Ok`；坏包是 7z / tar 的原话（哪个文件、什么错），密码问题按密码分类。
pub async fn check_archive_with_controls_and_progress(
    request: ArchiveCheckRequest,
    mut controls: FileOperationControls,
    progress: impl FnMut(ArchiveProgress) + Send + 'static,
) -> Result<(), FileError> {
    let format = archive_extraction_format_for_path(&request.archive).ok_or(
        FileError::Unsupported("archive format is not supported for checking"),
    )?;
    controls.wait_until_running().await?;
    match format {
        ArchiveExtractionFormat::Tar => {
            reject_tar_password(&request.archive, request.password.as_ref())?;
            feed_tar(
                &request.archive,
                checking_tar_command(),
                &[],
                &mut controls,
                progress,
            )
            .await
        }
        ArchiveExtractionFormat::Zip
        | ArchiveExtractionFormat::SevenZip
        | ArchiveExtractionFormat::Rar => check_with_seven_zip(&request, controls, progress).await,
    }
}

async fn check_with_seven_zip(
    request: &ArchiveCheckRequest,
    mut controls: FileOperationControls,
    mut progress: impl FnMut(ArchiveProgress),
) -> Result<(), FileError> {
    let entries = list_seven_zip_entries(
        &request.archive,
        request.password.as_ref(),
        &controls.cancellation_token(),
    )
    .await?;
    let total_entries = entries.iter().filter(|entry| !entry.is_directory()).count();
    let total_bytes = entries
        .iter()
        .filter(|entry| !entry.is_directory())
        .map(|entry| entry.member.len)
        .sum::<u64>();

    let mut command =
        tool_confinement::command(locate_seven_zip()?, &preview_tool_access(&request.archive));
    command.arg("t").arg("-y").arg("-bsp1").arg("-bso0");
    if let Some(password) = &request.password {
        command.arg(format!("-p{}", password.as_str()));
    }
    command.arg("--").arg(&request.archive).kill_on_drop(true);
    let outcome = run_seven_zip_job(command, Stdio::null(), &mut controls, |sample| {
        progress(ArchiveProgress {
            completed_bytes: total_bytes * u64::from(sample.percent) / 100,
            total_bytes,
            completed_entries: sample.completed_items.min(total_entries),
            total_entries: Some(total_entries),
        });
    })
    .await;
    match outcome {
        Ok(()) => {
            progress(ArchiveProgress {
                completed_bytes: total_bytes,
                total_bytes,
                completed_entries: total_entries,
                total_entries: Some(total_entries),
            });
            Ok(())
        }
        Err(SevenZipJobFailure::Interrupted(error)) => Err(error),
        Err(SevenZipJobFailure::Spawn(source)) => Err(FileError::Archive {
            path: request.archive.clone(),
            message: format!("could not run 7z: {source}"),
        }),
        Err(SevenZipJobFailure::Exited { status, stderr }) => Err(seven_zip_failure(
            &request.archive,
            request.password.is_some(),
            status,
            &[],
            &stderr,
        )),
    }
}
