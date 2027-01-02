//! 文件操作没做成时给人看的话。日志里还是错误自己的原文。

use std::path::Path;

use bennu_localization::{current_language, io_error_text_in, UiLanguage};
use desktop_linux::FileAccessError;
use file_core::{ArchiveDamage, ExternalTool, FileError, MountedInside, Refusal, UnrestoredEntry};

use crate::space_shortage_reason;

pub fn file_error_text(error: &FileError) -> String {
    file_error_text_in(error, current_language())
}

pub(crate) fn file_error_text_in(error: &FileError, language: UiLanguage) -> String {
    let reason = |source: &std::io::Error| {
        let mounted = source.get_ref().and_then(|error| error.downcast_ref());
        match mounted {
            Some(MountedInside(mount_point)) => tr_in!(
                language,
                "another disk is mounted at “%1”, unmount it first",
                mount_point.display()
            ),
            None => io_error_text_in(source, language),
        }
    };
    match error {
        FileError::ReadDirectory { path, source } | FileError::ReadEntry { path, source } => {
            tr_in!(
                language,
                "Could not read the folder “%1”: %2",
                path.display(),
                reason(source)
            )
        }
        FileError::Metadata { path, source } | FileError::Checksum { path, source } => tr_in!(
            language,
            "Could not read “%1”: %2",
            path.display(),
            reason(source)
        ),
        FileError::CreateDirectory { path, source } => tr_in!(
            language,
            "Could not create the folder “%1”: %2",
            path.display(),
            reason(source)
        ),
        FileError::CreateFile { path, source } => tr_in!(
            language,
            "Could not create the file “%1”: %2",
            path.display(),
            reason(source)
        ),
        FileError::CreateSymbolicLink { link, source, .. } => tr_in!(
            language,
            "Could not create the link “%1”: %2",
            link.display(),
            reason(source)
        ),
        FileError::Rename { from, to, source } => tr_in!(
            language,
            "Could not rename “%1” to “%2”: %3",
            from.display(),
            entry_name(to),
            reason(source)
        ),
        FileError::EntryMovesIncomplete {
            cause,
            unrestored,
            leftover_entries,
        } => {
            let mut parts = vec![file_error_text_in(cause, language)];
            if !unrestored.is_empty() {
                parts.push(tr_in!(
                    language,
                    "some items could not be put back: %1",
                    unrestored_items_text(unrestored, language)
                ));
            }
            parts.extend(leftover_entries.iter().map(|entry| {
                tr_in!(
                    language,
                    "Could not delete “%1”: %2",
                    entry.path.display(),
                    reason(&entry.error)
                )
            }));
            parts.join(&tr_in!(language, "; "))
        }
        FileError::Copy { from, to, source } => tr_in!(
            language,
            "Could not copy “%1” to “%2”: %3",
            entry_name(from),
            folder(to),
            reason(source)
        ),
        FileError::Move { from, to, source } => tr_in!(
            language,
            "Could not move “%1” to “%2”: %3",
            entry_name(from),
            folder(to),
            reason(source)
        ),
        FileError::PreserveTimes { path, source } => tr_in!(
            language,
            "Could not keep the dates of “%1”: %2",
            path.display(),
            reason(source)
        ),
        FileError::Flush { path, source } => tr_in!(
            language,
            "“%1” was not written to the disk completely (%2). The originals were kept.",
            path.display(),
            reason(source)
        ),
        FileError::Delete { path, source } => tr_in!(
            language,
            "Could not delete “%1”: %2",
            path.display(),
            reason(source)
        ),
        FileError::MoveToTrash { path, source } => tr_in!(
            language,
            "Could not move “%1” to the trash: %2",
            path.display(),
            reason(source)
        ),
        FileError::TrashUnavailable { path, reason } => tr_in!(
            language,
            "Could not move “%1” to the trash: %2",
            path.display(),
            reason
        ),
        FileError::TrashNotEmptied { first, others } => tr_in!(
            language,
            "%1 items were not deleted from the trash. The first: %2",
            others.len() + 1,
            file_error_text_in(first, language)
        ),
        FileError::Trash { path, message } => {
            tr_in!(language, "%1: %2", path.display(), message)
        }
        FileError::Archive { path, message }
        | FileError::Convert { path, message }
        | FileError::InvalidInput { path, message } => {
            tr_in!(language, "%1: %2", entry_name(path), message)
        }
        FileError::DamagedArchive { path, damage, .. } => {
            let name = entry_name(path);
            match damage {
                ArchiveDamage::Unreadable => tr_in!(
                    language,
                    "“%1” cannot be opened: it is damaged, or not an archive",
                    name
                ),
                ArchiveDamage::CutShort => tr_in!(
                    language,
                    "The end of “%1” is missing. It may not have finished downloading.",
                    name
                ),
                ArchiveDamage::LaterVolume => tr_in!(
                    language,
                    "“%1” is a later part of a split archive. Open the first part instead.",
                    name
                ),
            }
        }
        FileError::Refused { path, reason } => tr_in!(
            language,
            "%1: %2",
            entry_name(path),
            refusal_text(*reason, language)
        ),
        FileError::NoAudioTrack { path } => {
            tr_in!(language, "%1: the video has no sound", entry_name(path))
        }
        FileError::DamagedMedia { path } => tr_in!(
            language,
            "%1: the file is damaged or not in a format that can be read",
            entry_name(path)
        ),
        FileError::ArchivePasswordRequired { path } => {
            tr_in!(language, "“%1” needs a password", entry_name(path))
        }
        FileError::ArchiveInvalidPassword { path } => tr_in!(
            language,
            "The password for “%1” is not correct",
            entry_name(path)
        ),
        FileError::NotEnoughSpace(shortage) => space_shortage_reason(shortage),
        FileError::EntryNameCandidatesExhausted { base, directory } => tr_in!(
            language,
            "Every name like “%1” is taken in “%2”",
            base.to_string_lossy(),
            directory.display()
        ),
        FileError::InvalidEntryName { name, .. } => tr_in!(
            language,
            "“%1” cannot be used as a name",
            name.to_string_lossy()
        ),
        FileError::EntryNameTaken { path } => {
            tr_in!(language, "“%1” already exists", path.display())
        }
        FileError::Cancelled | FileError::ApplicationStopping => tr_in!(language, "Canceled"),
        FileError::ToolMissing(tool) => tool_missing_text(*tool, language),
        FileError::Unsupported(_) => error.to_string(),
    }
}

fn refusal_text(reason: Refusal, language: UiLanguage) -> String {
    match reason {
        Refusal::DirectoryIntoItself => tr_in!(language, "a folder cannot go inside itself"),
        Refusal::ReplacingItsSource => tr_in!(
            language,
            "what you are placing is inside it and would be lost with it"
        ),
        Refusal::LinkOverWhatItPointsTo => tr_in!(
            language,
            "the link you are placing points to it, so replacing it would lose the original"
        ),
        Refusal::SameItem => tr_in!(language, "this is the same item"),
        Refusal::SpecialFile => {
            tr_in!(language, "pipes, sockets and devices cannot be copied")
        }
        Refusal::SpecialFileInArchive => tr_in!(
            language,
            "this kind of archive cannot hold pipes, sockets or devices"
        ),
        Refusal::ArchiveInsideItsSource => tr_in!(
            language,
            "the archive cannot be saved inside a folder that goes into it"
        ),
        Refusal::ZipNameNotUtf8 => tr_in!(
            language,
            "ZIP cannot hold this name because it is not UTF-8. Choose another format."
        ),
        Refusal::HoldsTheTrash => {
            tr_in!(
                language,
                "it cannot go to the trash, the trash is inside it"
            )
        }
        Refusal::ChangedInTrash => tr_in!(
            language,
            "it has changed in the trash since it was listed. Look again, then retry."
        ),
    }
}

/// 以管理员身份做的那些没做成时的话。GIO 说的已经是系统语言的，原样带上。
pub fn access_error_text(error: FileAccessError) -> String {
    match error {
        FileAccessError::NotAuthorized => tr!("Administrator access was not granted."),
        FileAccessError::Unavailable(reason) => {
            tr!("Could not open as administrator: %1", reason)
        }
        FileAccessError::Exists(path) => tr!("“%1” already exists", path),
        FileAccessError::Canceled => tr!("Canceled"),
        FileAccessError::Failed(reason) => reason,
        error @ FileAccessError::NotARename(_) => error.to_string(),
    }
}

pub(crate) fn unrestored_items_text(items: &[UnrestoredEntry], language: UiLanguage) -> String {
    items
        .iter()
        .map(|item| {
            tr_in!(
                language,
                "%1 → %2 (%3)",
                item.original.display(),
                item.current.display(),
                file_error_text_in(&item.error, language)
            )
        })
        .collect::<Vec<_>>()
        .join(&tr_in!(language, "; "))
}

fn tool_missing_text(tool: ExternalTool, language: UiLanguage) -> String {
    match tool.install_command() {
        Some(command) => tr_in!(
            language,
            "This needs %1. Install it with:\n%2",
            tool,
            command
        ),
        None => tr_in!(
            language,
            "This needs %1. Install it with your system's package manager.",
            tool
        ),
    }
}

pub(crate) fn entry_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

fn folder(path: &Path) -> String {
    path.parent().unwrap_or(path).to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_copy_says_what_where_and_why_in_the_interface_language() {
        let full = FileError::Copy {
            from: "/home/me/电影.mkv".into(),
            to: "/run/media/me/STICK/电影.mkv".into(),
            source: std::io::Error::from_raw_os_error(27),
        };
        assert_eq!(
            file_error_text_in(&full, UiLanguage::Chinese),
            "没能把“电影.mkv”复制到“/run/media/me/STICK”：这个盘放不下这么大的单个文件"
        );
        assert_eq!(
            file_error_text_in(&full, UiLanguage::English),
            "Could not copy “电影.mkv” to “/run/media/me/STICK”: this disk cannot hold a file this large"
        );
    }

    #[test]
    fn what_can_never_work_is_said_with_its_reason() {
        let say = |error| file_error_text_in(&error, UiLanguage::Chinese);
        assert_eq!(
            say(FileError::Refused {
                path: "/home/me/项目/项目".into(),
                reason: Refusal::DirectoryIntoItself,
            }),
            "项目：文件夹不能放进它自己里面"
        );
        assert_eq!(
            say(FileError::Delete {
                path: "/home/me/服务器".into(),
                source: std::io::Error::other(MountedInside("/home/me/服务器/数据".into())),
            }),
            "删不掉“/home/me/服务器”：“/home/me/服务器/数据”那里挂着别的盘，先卸载它"
        );
    }

    #[test]
    fn trash_trouble_says_what_stayed_and_why() {
        let say = |error| file_error_text_in(&error, UiLanguage::Chinese);
        assert_eq!(
            say(FileError::MoveToTrash {
                path: "/etc/hosts".into(),
                source: std::io::ErrorKind::PermissionDenied.into(),
            }),
            "没能把“/etc/hosts”移到回收站：没有权限"
        );
        let kept = |name: &str| FileError::Delete {
            path: name.into(),
            source: std::io::ErrorKind::PermissionDenied.into(),
        };
        assert_eq!(
            say(FileError::TrashNotEmptied {
                first: Box::new(kept("/a")),
                others: vec![kept("/b")],
            }),
            "回收站里有 2 项没删掉。头一个：删不掉“/a”：没有权限"
        );
    }

    #[test]
    fn missing_sound_is_explained_in_the_interface_language() {
        let error = FileError::NoAudioTrack {
            path: "/videos/silent.mp4".into(),
        };
        assert_eq!(
            file_error_text_in(&error, UiLanguage::Chinese),
            "silent.mp4：视频里没有声音"
        );
    }
}
