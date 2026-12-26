//! 压缩成 zip / 7z：走系统 7z。总进度按 7z 报的百分比走，7z 不报单个文件的字节进度。

use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use super::{ArchiveCreationRequest, ArchiveFormat, ArchiveSources};
use crate::seven_zip_job::{locate_seven_zip, run_seven_zip_job, SevenZipJobFailure};
use crate::tool_names::{argument_bytes, names_on_stdin, MOST_ARGUMENT_BYTES};
use crate::{ArchiveProgress, FileError, FileOperationControls};

pub(super) async fn write_archive_with_seven_zip(
    request: &ArchiveCreationRequest,
    sources: &ArchiveSources,
    archive: &Path,
    mut controls: FileOperationControls,
    mut progress: impl FnMut(ArchiveProgress),
) -> Result<(), FileError> {
    let could_not_run = |source: std::io::Error| FileError::Archive {
        path: request.target.clone(),
        message: format!("could not run 7z: {source}"),
    };
    let (arguments, listed) = divide_names(&sources.relative_sources);
    let mut command = seven_zip_archive_command(&locate_seven_zip()?, request);
    let mut input = Stdio::null();
    if !listed.is_empty() {
        command.arg("-scsUTF-8").arg("-i@/dev/stdin");
        input = names_on_stdin(&listed).map_err(could_not_run)?;
    }
    command
        .current_dir(&sources.base_directory)
        .arg("--")
        .arg(archive)
        .args(arguments);
    let total_bytes = sources.total_bytes;
    let total_entries = sources.entries.len();
    run_seven_zip_job(command, input, &mut controls, |sample| {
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
        SevenZipJobFailure::Spawn(source) => could_not_run(source),
        SevenZipJobFailure::Exited { status, stderr } => FileError::Archive {
            path: request.target.clone(),
            message: match String::from_utf8_lossy(&stderr).trim() {
                "" => format!("7z exited with status {status}"),
                stderr => stderr.to_owned(),
            },
        },
    })
}

/// 命令行放得下的名字，和其余的写成的清单：一行一个，两头加引号（不加的话 7z 会去掉名字两头的空格）。清单里
/// 写不了换行和不是 UTF-8 的名字，它们总在命令行上。
fn divide_names(sources: &[PathBuf]) -> (Vec<&Path>, Vec<u8>) {
    let mut room = MOST_ARGUMENT_BYTES;
    let mut arguments = Vec::new();
    let mut listed = Vec::new();
    for source in sources {
        let size = argument_bytes(source.as_os_str());
        let one_line = source.to_str().filter(|name| !name.contains(['\n', '\r']));
        match one_line {
            Some(name) if size > room => {
                listed.push(b'"');
                listed.extend(name.as_bytes());
                listed.extend(b"\"\n");
            }
            Some(_) | None => {
                room = room.saturating_sub(size);
                arguments.push(source.as_path());
            }
        }
    }
    (arguments, listed)
}

fn seven_zip_archive_command(program: &Path, request: &ArchiveCreationRequest) -> Command {
    let mut command = tool_confinement::file_operation_command(program);
    command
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
    command
}
