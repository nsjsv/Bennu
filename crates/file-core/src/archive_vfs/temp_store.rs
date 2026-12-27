//! 从包里解出来、交给别的程序打开（或接着往里浏览）的文件。
//!
//! 包内嵌套的压缩包没法直接读，双击包内的文件要交给别的程序，都得先解成真实文件。解过的留在系统临时目录里
//! 只有自己进得去的一个文件夹，再开时直接用；临时目录由操作系统清理。

use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use super::tree::ArchiveMemberTree;
use super::ResolvedArchivePath;
use crate::archive_extraction::archive_extraction_format_for_path;
use crate::seven_zip_job::{locate_seven_zip, seven_zip_failure};
use crate::tar_job::{collect_output, previewing_tar_command, tar_failure};
use crate::{ArchiveExtractionFormat, ArchivePassword, FileError};

/// 解出边界链最内层的归档，返回能直接读取的真实文件路径。单层（普通压缩包）原样返回。
pub(crate) async fn materialize_innermost_archive(
    boundaries: &[PathBuf],
    cancellation: CancellationToken,
) -> Result<PathBuf, FileError> {
    let outermost = &boundaries[0];
    let mut archive = outermost.clone();
    // 自外向内一层一层解：第 i 层归档是第 i-1 层归档里的成员文件。
    for index in 1..boundaries.len() {
        if cancellation.is_cancelled() {
            return Err(FileError::Cancelled);
        }
        let member = boundaries[index]
            .strip_prefix(&boundaries[index - 1])
            .expect("boundary chain entries share the outermost prefix");
        archive = materialize_member(outermost, &boundaries[index], &archive, member, None).await?;
    }
    Ok(archive)
}

/// 把单个包内成员解成能直接打开的文件，返回它的真实路径。加密包没给密码时返回
/// `ArchivePasswordRequired`。
pub(crate) async fn materialize_member_for_open(
    resolved: &ResolvedArchivePath,
    password: Option<&ArchivePassword>,
    cancellation: CancellationToken,
) -> Result<PathBuf, FileError> {
    let archive = materialize_innermost_archive(&resolved.boundaries, cancellation).await?;
    let innermost = resolved.boundaries.last().expect("边界链至少有一层");
    materialize_member(
        &resolved.boundaries[0],
        &innermost.join(&resolved.inner),
        &archive,
        &resolved.inner,
        password,
    )
    .await
}

/// `archive` 里的 `member` 解成真实文件；这个包没变过、已经解过就直接用。`virtual_path` 是它在最外层归档
/// 里的完整路径。
///
/// 整个写完才换成正式名：别处同时在开的、解到一半失败的，都不会看到半截文件。只读：改了存不回包里，打开
/// 它的程序会说明这是只读的，不让人以为改好了。
async fn materialize_member(
    outermost: &Path,
    virtual_path: &Path,
    archive: &Path,
    member: &Path,
    password: Option<&ArchivePassword>,
) -> Result<PathBuf, FileError> {
    let directory = private_root()
        .and_then(|root| private_directory(root.join(member_key(outermost, virtual_path)?)))
        .map_err(|source| FileError::CreateDirectory {
            path: std::env::temp_dir(),
            source,
        })?;
    let destination = directory.join(member.file_name().expect("成员都有名字"));
    let extract_failed = |source| FileError::Archive {
        path: archive.to_path_buf(),
        message: format!("{}: {source}", destination.display()),
    };
    if destination.try_exists().map_err(extract_failed)? {
        return Ok(destination);
    }
    let (partial, partial_path) = tempfile::NamedTempFile::new_in(&directory)
        .map_err(extract_failed)?
        .into_parts();
    partial
        .set_permissions(std::fs::Permissions::from_mode(0o400))
        .map_err(extract_failed)?;
    extract_file_member(
        archive,
        member,
        tokio::fs::File::from_std(partial),
        password,
    )
    .await?;
    partial_path
        .persist(&destination)
        .map_err(|error| extract_failed(error.error))?;
    Ok(destination)
}

/// 最外层归档换过、改过，键就变了，不会把旧内容当成现在的。
fn member_key(outermost: &Path, virtual_path: &Path) -> io::Result<String> {
    let archive = std::fs::metadata(outermost)?;
    let mut hasher = blake3::Hasher::new();
    for number in [
        archive.dev(),
        archive.ino(),
        archive.size(),
        archive.mtime() as u64,
        archive.mtime_nsec() as u64,
        archive.ctime() as u64,
        archive.ctime_nsec() as u64,
    ] {
        hasher.update(&number.to_le_bytes());
    }
    hasher.update(virtual_path.as_os_str().as_bytes());
    Ok(hasher.finalize().to_hex().to_string())
}

fn private_root() -> io::Result<PathBuf> {
    let user = rustix::process::geteuid().as_raw();
    private_directory(std::env::temp_dir().join(format!("bennu-archives-{user}")))
}

/// 只有自己进得去的文件夹。系统临时目录谁都能写：已经有的要真是自己的、别人进不来，不然别人能先占住这个
/// 名字，看到、换掉解出来的东西。
fn private_directory(directory: PathBuf) -> io::Result<PathBuf> {
    match std::fs::DirBuilder::new().mode(0o700).create(&directory) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        created => return created.map(|()| directory),
    }
    let existing = std::fs::symlink_metadata(&directory)?;
    let is_private = existing.is_dir()
        && existing.uid() == rustix::process::geteuid().as_raw()
        && existing.mode() & 0o077 == 0;
    if !is_private {
        return Err(io::Error::other(format!(
            "{} is not a private folder of this user",
            directory.display()
        )));
    }
    Ok(directory)
}

/// 按显示用的包内路径解出一个文件成员：先列目录找到它在包里原样存的名字
/// （中文 Windows 打的 zip 里是 GBK 字节），再按那个名字解。
async fn extract_file_member(
    archive: &Path,
    inner: &Path,
    output: tokio::fs::File,
    password: Option<&ArchivePassword>,
) -> Result<(), FileError> {
    let format = archive_extraction_format_for_path(archive).ok_or(FileError::Unsupported(
        "archive format is not supported for member extraction",
    ))?;
    let members = crate::archive_listing::list_archive_members_with_format(archive, format).await?;
    let tree = ArchiveMemberTree::build(members.iter().cloned());
    let stored = tree.stored_file(inner).ok_or_else(|| FileError::Archive {
        path: archive.to_path_buf(),
        message: format!("archive member not found: {}", inner.display()),
    })?;
    // 同一个文件可以存了不止一份（往 tar 后面追加的、zip 里重复写的），整包解出来留下的是最后一份。
    let mut copies = members
        .iter()
        .filter(|member| member.stored_path == stored)
        .map(|member| member.len)
        .collect::<Vec<_>>();
    copies.pop();
    extract_member(archive, format, stored, &copies, output, password).await
}

/// 成员解到 stdout、写进 `output`：zip/7z/rar 用 `7z e -so`，tar 一类用 `tar -x -O`。
/// 两边都按字面匹配名字，不当通配符。`earlier_copies` 是同名的、排在它前面的几份各多大。
async fn extract_member(
    archive: &Path,
    format: ArchiveExtractionFormat,
    stored_member: &[u8],
    earlier_copies: &[u64],
    output: tokio::fs::File,
    password: Option<&ArchivePassword>,
) -> Result<(), FileError> {
    let member = OsStr::from_bytes(stored_member);
    // tar 数得出要第几份；7z 会把同名的几份接着写出来，前面的跳过去。
    let (command, skipped_bytes) = match format {
        ArchiveExtractionFormat::Tar => {
            let mut command = previewing_tar_command(archive);
            command
                .arg("-x")
                .arg("-O")
                .arg("--no-wildcards")
                .arg(format!("--occurrence={}", earlier_copies.len() + 1))
                .arg("-f")
                .arg(archive)
                .arg("--")
                .arg(member);
            (command, 0)
        }
        ArchiveExtractionFormat::Zip
        | ArchiveExtractionFormat::SevenZip
        | ArchiveExtractionFormat::Rar => {
            let mut command = tool_confinement::command(
                locate_seven_zip()?,
                &crate::archive_listing::preview_tool_access(archive),
            );
            // 没有密码时给空的 `-p`：7z 不会停下来问（stdin 已关），直接报需要密码。
            command
                .arg("e")
                .arg("-so")
                .arg("-bd")
                .arg("-bsp0")
                .arg("-y")
                .arg(match password {
                    Some(password) => format!("-p{}", password.as_str()),
                    None => "-p".to_owned(),
                })
                .arg("-spd")
                .arg("--")
                .arg(archive)
                .arg(member)
                .stdin(Stdio::null())
                .kill_on_drop(true);
            let skipped_bytes = earlier_copies
                .iter()
                .fold(0_u64, |total, len| total.saturating_add(*len));
            (command, skipped_bytes)
        }
    };
    match run_member_to_file(command, skipped_bytes, output).await {
        Ok(()) => Ok(()),
        Err(MemberFailure::Io(source)) => Err(FileError::Archive {
            path: archive.to_path_buf(),
            message: source.to_string(),
        }),
        Err(MemberFailure::Exited { status, stderr }) => Err(match format {
            ArchiveExtractionFormat::Tar => tar_failure(archive, status, &stderr),
            _ => seven_zip_failure(archive, password.is_some(), status, &[], &stderr),
        }),
    }
}

enum MemberFailure {
    Io(std::io::Error),
    Exited { status: ExitStatus, stderr: Vec<u8> },
}

/// 子进程 stdout 去掉开头 `skipped_bytes`，拷进目标文件。stderr 与拷贝并发读尽：子进程往 stderr 写诊断的同时 stdout
/// 一直在流式输出，等 stdout 读完再收 stderr 会因管道写端阻塞互相卡死。
async fn run_member_to_file(
    mut command: Command,
    skipped_bytes: u64,
    mut output: tokio::fs::File,
) -> Result<(), MemberFailure> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(MemberFailure::Io)?;
    let mut stdout = child.stdout.take().expect("member stdout is piped");
    let stderr = collect_output(child.stderr.take().expect("member stderr is piped"));
    let copied = async {
        let mut skipped = (&mut stdout).take(skipped_bytes);
        tokio::io::copy(&mut skipped, &mut tokio::io::sink()).await?;
        tokio::io::copy(&mut stdout, &mut output).await
    }
    .await;
    let written = match copied {
        Ok(_) => output.flush().await,
        Err(error) => {
            // 拷贝中断（目标盘写满等）时子进程会因 stdout 管道塞满而永不退出，stderr 也就永不
            // 结束：必须先杀掉它。
            let _ = child.start_kill();
            Err(error)
        }
    };
    let stderr = stderr.await.unwrap_or_default();
    written.map_err(MemberFailure::Io)?;
    let status = child.wait().await.map_err(MemberFailure::Io)?;
    if !status.success() {
        return Err(MemberFailure::Exited { status, stderr });
    }
    Ok(())
}
