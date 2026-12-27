//! 7z 解出来的链接照包里存的样子放，和 tar 一致。7z 自己会动它们：往上走的（`node_modules/.bin` 里全是）
//! 当成危险的不解，绝对路径的改成指进解压的文件夹，指向 `/` 的一声不响地漏掉。

use std::io;
use std::path::Path;
use std::process::Stdio;

use filetime::FileTime;

use super::display_names::{entry_metadata, extracted_entry, extracted_folder, keeping_time_of};
use crate::archive_listing::ArchiveListingEntry;
use crate::{FileError, FileKind};

/// 链接指到哪儿都建。25.01 起才认，也是从那时起 7z 等别的都写完了才建链接，没有东西会顺着链接写到外面。
const KEEP_EVERY_LINK: &str = "-snld20";
/// 更早的 7z 边写边建，这个开关也只放行指在包里的，其余的照旧报出来。连着几个链接还是绕得出去，要有
/// landlock 拦着才用。
const KEEP_LINKS_INSIDE: &str = "-snld";

/// 包里有链接时才给开关，没有的不为它多起一次 7z。
pub(crate) async fn link_switch(
    program: &Path,
    members: &[ArchiveListingEntry],
) -> io::Result<Option<&'static str>> {
    if links(members).next().is_none() {
        return Ok(None);
    }
    let recognized =
        tool_confinement::command(program, &tool_confinement::ToolAccess::system_only())
            .args(["i", KEEP_EVERY_LINK])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await?;
    Ok(if recognized.success() {
        Some(KEEP_EVERY_LINK)
    } else {
        tool_confinement::files_are_restricted().then_some(KEEP_LINKS_INSIDE)
    })
}

/// 绝对路径的链接被改成了指进 `destination`，把加上去的那一截去掉。
pub(crate) fn undo_rewritten_links(
    destination: &Path,
    members: &[ArchiveListingEntry],
) -> Result<(), FileError> {
    let mut links = links(members).peekable();
    if links.peek().is_none() {
        return Ok(());
    }
    // 7z 加的是它的工作目录，系统给出的那个写法（链接都走到头）。
    let added = destination
        .canonicalize()
        .map_err(|source| FileError::Metadata {
            path: destination.to_path_buf(),
            source,
        })?;
    for link in links {
        // 同名的两项后来的盖掉先来的，剩下的那个不一定是链接。
        let Some((path, written)) = extracted_entry(destination, link.stored())?
            .filter(|(_, written)| written.is_symlink())
        else {
            continue;
        };
        let target = path.read_link().map_err(|source| FileError::Metadata {
            path: path.clone(),
            source,
        })?;
        let Ok(stored) = target.strip_prefix(&added) else {
            continue;
        };
        let folder = path.parent().expect("解出来的都在 destination 里");
        keeping_time_of(folder, || {
            std::fs::remove_file(&path).map_err(|source| FileError::Delete {
                path: path.clone(),
                source,
            })?;
            let modified = FileTime::from_last_modification_time(&written);
            create_link(&Path::new("/").join(stored), &path, modified)
        })?;
    }
    Ok(())
}

/// 指向 `/` 的，7z 去掉开头的斜杠就不剩什么了，不建也不报。只在全部解好以后用：那时还缺的只有它们（存的是
/// 指到哪儿，就一个字）。
pub(crate) fn create_links_to_root(
    destination: &Path,
    members: &[ArchiveListingEntry],
) -> Result<(), FileError> {
    for link in links(members).filter(|link| link.len == 1) {
        let stored = link.stored();
        let (Some(folder), Some(name)) = (stored.parent(), stored.file_name()) else {
            continue;
        };
        // 只解一部分时，没选的那些连文件夹都不在。
        let Some(folder) = extracted_folder(destination, folder)? else {
            continue;
        };
        let path = folder.join(name);
        if entry_metadata(&path)?.is_none() {
            let modified = link.modified.map_or_else(FileTime::now, FileTime::from);
            keeping_time_of(&folder, || create_link(Path::new("/"), &path, modified))?;
        }
    }
    Ok(())
}

fn links(members: &[ArchiveListingEntry]) -> impl Iterator<Item = &ArchiveListingEntry> {
    members
        .iter()
        .filter(|member| member.kind == FileKind::Symlink)
}

fn create_link(target: &Path, link: &Path, modified: FileTime) -> Result<(), FileError> {
    std::os::unix::fs::symlink(target, link).map_err(|source| FileError::CreateSymbolicLink {
        link: link.to_path_buf(),
        target: target.to_path_buf(),
        source,
    })?;
    // 有的网络位置不让设时间，见 `keeping_time_of`。
    let _ = filetime::set_symlink_file_times(link, modified, modified);
    Ok(())
}
