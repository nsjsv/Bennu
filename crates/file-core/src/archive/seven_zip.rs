//! 压缩成 zip / 7z：走系统 7z。总进度按 7z 报的百分比走，7z 不报单个文件的字节进度。

use std::path::Path;

use tokio::process::Command;

use super::{ArchiveCreationRequest, ArchiveFormat, ArchiveSources};
use crate::seven_zip_job::{locate_seven_zip, run_seven_zip_job, SevenZipJobFailure};
use crate::{ArchiveProgress, FileError, FileOperationControls};

pub(super) async fn write_archive_with_seven_zip(
    request: &ArchiveCreationRequest,
    sources: &ArchiveSources,
    archive: &Path,
    mut controls: FileOperationControls,
    mut progress: impl FnMut(ArchiveProgress),
) -> Result<(), FileError> {
    let command = seven_zip_archive_command(&locate_seven_zip()?, request, sources, archive);
    let total_bytes = sources.total_bytes;
    let total_entries = sources.entries.len();
    run_seven_zip_job(command, &mut controls, |sample| {
        progress(ArchiveProgress {
            completed_bytes: total_bytes * u64::from(sample.percent) / 100,
            total_bytes,
            completed_entries: sample.completed_items.min(total_entries),
            total_entries: Some(total_entries),
        });
    })
    .await
    .map_err(|failure| match failure {
        SevenZipJobFailure::Interrupted(error) => error,
        SevenZipJobFailure::Spawn(source) => FileError::Archive {
            path: request.target.clone(),
            message: format!("could not run 7z: {source}"),
        },
        SevenZipJobFailure::Exited { status, stderr } => FileError::Archive {
            path: request.target.clone(),
            message: match String::from_utf8_lossy(&stderr).trim() {
                "" => format!("7z exited with status {status}"),
                stderr => stderr.to_owned(),
            },
        },
    })
}

fn seven_zip_archive_command(
    program: &Path,
    request: &ArchiveCreationRequest,
    sources: &ArchiveSources,
    archive: &Path,
) -> Command {
    let mut command = tool_confinement::file_operation_command(program);
    command
        .current_dir(&sources.base_directory)
        .arg("a")
        .arg(match request.format {
            ArchiveFormat::Zip => "-tzip",
            ArchiveFormat::SevenZip => "-t7z",
            ArchiveFormat::TarGz | ArchiveFormat::TarXz | ArchiveFormat::TarZst => {
                unreachable!("tar archives are created with tar")
            }
        })
        .arg(request.compression_level.seven_zip_level())
        .arg("-y")
        // 名字按字面用：叫 `*` 的文件不当通配符，不然整个文件夹都进了包。
        .arg("-spd")
        // 链接存成链接。
        .arg("-snl")
        .arg("-bsp1")
        .arg("-bso0");
    if request.format == ArchiveFormat::Zip {
        // 非 ASCII 的名字按 UTF-8 写并打上标记，别的系统解出来不乱码。
        command.arg("-mcu=on");
    }
    if let Some(volume_size) = request.volume_size {
        command.arg(format!("-v{volume_size}b"));
    }
    if let Some(password) = &request.password {
        command.arg(format!("-p{}", password.as_str()));
        if request.format == ArchiveFormat::SevenZip {
            command.arg("-mhe=on");
        }
        if request.format == ArchiveFormat::Zip {
            command.arg("-mem=AES256");
        }
    }
    command.arg("--").arg(archive);
    for source in &sources.relative_sources {
        command.arg(source);
    }
    command
}
