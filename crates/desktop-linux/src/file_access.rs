//! 一头或两头要以管理员身份的文件操作，经 GIO 一步一步做：查一项、列一层、建文件夹、拷一个
//! 文件、改名移动、删一项。以管理员身份的一头走 GVfs 的 admin 后端（`admin:///路径`），自己的
//! 一头走 `file:///路径`；整棵树怎么走、冲突怎么办由调用方（文件操作队列）决定。
//!
//! 授权见 `admin_files`：每个操作 GVfs 都问 polkit，过期了会再弹框，所以这些只在用户要的
//! 操作里用。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gio::glib::{self, MainContext};
use gio::prelude::{CancellableExt, FileEnumeratorExt, FileExt, FileExtManual, OutputStreamExt};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::gio_runtime::run_on_gio_thread;

/// 从哪儿读、往哪儿写：自己按路径，还是以管理员身份经 admin 后端。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileAccess {
    Own,
    Administrator,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FileAccessError {
    /// 以管理员身份时授权框被拒、被关掉，或者桌面里没有能弹框的授权程序。
    #[error("administrator access was not granted")]
    NotAuthorized,
    /// 系统的 GVfs 没有 admin 后端。
    #[error("administrator access needs the GVfs admin backend: {0}")]
    Unavailable(String),
    #[error("{0} already exists")]
    Exists(String),
    #[error("canceled")]
    Canceled,
    /// 移动做不成一次改名（跨文件系统、文件夹要整棵搬）：调用方改成复制再删除。
    #[error("cannot move {0} by renaming it")]
    NotARename(String),
    #[error("{0}")]
    Failed(String),
}

/// 一项本身的样子（不跟随链接：链接就是链接）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessEntryInfo {
    pub kind: AccessEntryKind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub identity: AccessEntryIdentity,
}

/// 是哪一个东西：经链接目录、绑定挂载走到的同一个，路径不同，这个一样。两头用哪个身份看都一样。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AccessEntryIdentity {
    device: u32,
    inode: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessEntryKind {
    Directory,
    File,
    Symlink,
    Other,
}

const INFO_ATTRIBUTES: &str =
    "standard::name,standard::type,standard::size,time::modified,time::modified-usec,\
     unix::device,unix::inode";

/// `path` 现在是什么；没有这一项时是 `None`。
pub async fn access_entry_info(
    path: PathBuf,
    access: FileAccess,
) -> Result<Option<AccessEntryInfo>, FileAccessError> {
    query_entry(path, access, gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS).await
}

/// `path` 指着的最终是哪一个东西（跟随链接）；没有、链接断了时是 `None`。
pub async fn access_followed_identity(
    path: PathBuf,
    access: FileAccess,
) -> Result<Option<AccessEntryIdentity>, FileAccessError> {
    let followed = query_entry(path, access, gio::FileQueryInfoFlags::NONE).await?;
    Ok(followed
        .filter(|info| info.kind != AccessEntryKind::Symlink)
        .map(|info| info.identity))
}

async fn query_entry(
    path: PathBuf,
    access: FileAccess,
    flags: gio::FileQueryInfoFlags,
) -> Result<Option<AccessEntryInfo>, FileAccessError> {
    on_gio_thread(access, move || async move {
        match gio_file(&path, access)?
            .query_info_future(INFO_ATTRIBUTES, flags, glib::Priority::DEFAULT)
            .await
        {
            Ok(info) => Ok(Some(entry_info(&info))),
            Err(error) if error.matches(gio::IOErrorEnum::NotFound) => Ok(None),
            Err(error) => Err(classify(error, access)),
        }
    })
    .await
}

/// 列出文件夹里的一层（不排序，链接按链接本身）。
pub async fn access_list_directory(
    directory: PathBuf,
    access: FileAccess,
) -> Result<Vec<(OsString, AccessEntryInfo)>, FileAccessError> {
    on_gio_thread(access, move || async move {
        let children = gio_file(&directory, access)?
            .enumerate_children_future(
                INFO_ATTRIBUTES,
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                glib::Priority::DEFAULT,
            )
            .await
            .map_err(|error| classify(error, access))?;
        let mut entries = Vec::new();
        loop {
            let infos = children
                .next_files_future(256, glib::Priority::DEFAULT)
                .await
                .map_err(|error| classify(error, access))?;
            if infos.is_empty() {
                return Ok(entries);
            }
            entries.extend(
                infos
                    .iter()
                    .map(|info| (info.name().into_os_string(), entry_info(info))),
            );
        }
    })
    .await
}

/// 建一个文件夹；已经有了报 `Exists`。
pub async fn access_make_directory(
    path: PathBuf,
    access: FileAccess,
) -> Result<(), FileAccessError> {
    on_gio_thread(access, move || async move {
        gio_file(&path, access)?
            .make_directory_future(glib::Priority::DEFAULT)
            .await
            .map_err(|error| classify(error, access))
    })
    .await
}

/// 建一个空文件；已经有了报 `Exists`。
pub async fn access_create_file(path: PathBuf, access: FileAccess) -> Result<(), FileAccessError> {
    on_gio_thread(access, move || async move {
        let classify = |error| classify(error, access);
        let stream = gio_file(&path, access)?
            .create_future(gio::FileCreateFlags::NONE, glib::Priority::DEFAULT)
            .await
            .map_err(classify)?;
        stream
            .close_future(glib::Priority::DEFAULT)
            .await
            .map_err(classify)
    })
    .await
}

/// 拷一个文件或链接（链接拷成链接）到 `target`；目标已有报 `Exists`，不覆盖。
/// 新文件按目标一头的默认权限建，不带上源的属主和权限。拷了多少字节经 `copied` 报出来。
pub async fn access_copy_file(
    source: (PathBuf, FileAccess),
    target: (PathBuf, FileAccess),
    copied: impl Fn(u64) + Send + 'static,
    cancel: CancellationToken,
) -> Result<(), FileAccessError> {
    let either_is_administrator = [source.1, target.1].contains(&FileAccess::Administrator);
    let access = if either_is_administrator {
        FileAccess::Administrator
    } else {
        FileAccess::Own
    };
    on_gio_thread(access, move || async move {
        let from = gio_file(&source.0, source.1)?;
        let to = gio_file(&target.0, target.1)?;
        let cancellable = cancellable_for(cancel);
        let (finished, sender) = tokio::sync::oneshot::channel();
        from.copy_async(
            &to,
            gio::FileCopyFlags::NOFOLLOW_SYMLINKS | gio::FileCopyFlags::TARGET_DEFAULT_PERMS,
            glib::Priority::DEFAULT,
            Some(&cancellable),
            Some(Box::new(move |done, _total| {
                copied(u64::try_from(done).unwrap_or(0));
            })),
            move |result| {
                let _ = finished.send(result);
            },
        );
        match sender.await {
            Ok(result) => result.map_err(|error| classify(error, access)),
            Err(_) => Err(FileAccessError::Canceled),
        }
    })
    .await
}

/// 同一头里改名、移到别处：做得成一次改名才做（不拷），不然报 `NotARename`；目标已有报 `Exists`。
pub async fn access_rename_to(
    source: PathBuf,
    target: PathBuf,
    access: FileAccess,
) -> Result<(), FileAccessError> {
    move_by_renaming(source, target, access, gio::FileCopyFlags::NONE).await
}

/// 改名盖掉已有的文件或链接，一步换好：那个名字一刻也不会空着。两头都不能是文件夹。
pub async fn access_rename_over(
    source: PathBuf,
    target: PathBuf,
    access: FileAccess,
) -> Result<(), FileAccessError> {
    move_by_renaming(source, target, access, gio::FileCopyFlags::OVERWRITE).await
}

async fn move_by_renaming(
    source: PathBuf,
    target: PathBuf,
    access: FileAccess,
    existing_target: gio::FileCopyFlags,
) -> Result<(), FileAccessError> {
    on_gio_thread(access, move || async move {
        let (moved, _progress) = gio_file(&source, access)?.move_future(
            &gio_file(&target, access)?,
            existing_target
                | gio::FileCopyFlags::NOFOLLOW_SYMLINKS
                | gio::FileCopyFlags::NO_FALLBACK_FOR_MOVE,
            glib::Priority::DEFAULT,
        );
        moved
            .await
            .map_err(|error| match error.kind::<gio::IOErrorEnum>() {
                Some(
                    gio::IOErrorEnum::WouldRecurse
                    | gio::IOErrorEnum::WouldMerge
                    | gio::IOErrorEnum::NotSupported,
                ) => FileAccessError::NotARename(source.display().to_string()),
                _ => classify(error, access),
            })
    })
    .await
}

/// 删一项：文件、链接或空文件夹。不进回收站。
pub async fn access_delete(path: PathBuf, access: FileAccess) -> Result<(), FileAccessError> {
    on_gio_thread(access, move || async move {
        gio_file(&path, access)?
            .delete_future(glib::Priority::DEFAULT)
            .await
            .map_err(|error| classify(error, access))
    })
    .await
}

/// 在 GIO 线程上做 `work`；以管理员身份的先挂上 admin 后端。
async fn on_gio_thread<T, Work, Started>(
    access: FileAccess,
    work: Work,
) -> Result<T, FileAccessError>
where
    T: Send + 'static,
    Work: FnOnce() -> Started + Send + 'static,
    Started: std::future::Future<Output = Result<T, FileAccessError>> + 'static,
{
    run_on_gio_thread(move |_| async move {
        if access == FileAccess::Administrator {
            mount_admin_backend().await?;
        }
        work().await
    })
    .await
    .map_err(|error| FileAccessError::Failed(error.to_string()))?
}

/// admin 后端整个是一个挂载，挂一次就够；已经挂着算成功。只能在 GIO 线程上调用。
pub(crate) async fn mount_admin_backend() -> Result<(), FileAccessError> {
    match gio::File::for_uri("admin:///")
        .mount_enclosing_volume_future(gio::MountMountFlags::NONE, None::<&gio::MountOperation>)
        .await
    {
        Err(error) if !error.matches(gio::IOErrorEnum::AlreadyMounted) => {
            Err(classify(error, FileAccess::Administrator))
        }
        _ => Ok(()),
    }
}

pub(crate) fn admin_uri(path: &Path) -> Option<String> {
    let uri = glib::filename_to_uri(path, None).ok()?;
    Some(format!("admin://{}", uri.strip_prefix("file://")?))
}

pub(crate) fn gio_file(path: &Path, access: FileAccess) -> Result<gio::File, FileAccessError> {
    match access {
        FileAccess::Own => Ok(gio::File::for_path(path)),
        FileAccess::Administrator => admin_uri(path)
            .map(|uri| gio::File::for_uri(&uri))
            .ok_or_else(|| {
                FileAccessError::Failed(format!("{} is not a local path", path.display()))
            }),
    }
}

/// GIO 的取消只能在 GIO 线程上用：令牌取消时在这里取消它。只能在 GIO 线程上调用。
fn cancellable_for(cancel: CancellationToken) -> gio::Cancellable {
    let cancellable = gio::Cancellable::new();
    let canceled = cancellable.clone();
    MainContext::ref_thread_default().spawn_local(async move {
        cancel.cancelled().await;
        canceled.cancel();
    });
    cancellable
}

fn entry_info(info: &gio::FileInfo) -> AccessEntryInfo {
    AccessEntryInfo {
        kind: match info.file_type() {
            gio::FileType::Directory => AccessEntryKind::Directory,
            gio::FileType::Regular => AccessEntryKind::File,
            gio::FileType::SymbolicLink => AccessEntryKind::Symlink,
            _ => AccessEntryKind::Other,
        },
        size: u64::try_from(info.size()).unwrap_or(0),
        modified: modified_time(info),
        identity: AccessEntryIdentity {
            device: info.attribute_uint32(gio::FILE_ATTRIBUTE_UNIX_DEVICE),
            inode: info.attribute_uint64(gio::FILE_ATTRIBUTE_UNIX_INODE),
        },
    }
}

pub(crate) fn modified_time(info: &gio::FileInfo) -> Option<SystemTime> {
    info.has_attribute(gio::FILE_ATTRIBUTE_TIME_MODIFIED)
        .then(|| {
            UNIX_EPOCH
                + Duration::from_secs(info.attribute_uint64(gio::FILE_ATTRIBUTE_TIME_MODIFIED))
                + Duration::from_micros(u64::from(
                    info.attribute_uint32(gio::FILE_ATTRIBUTE_TIME_MODIFIED_USEC),
                ))
        })
}

/// 按错误码分，不看（按系统语言翻译过的）消息。拒绝授权、关掉授权框时 GVfs 报
/// PERMISSION_DENIED；自己的一头报这个就是真没权限，原样说。
pub(crate) fn classify(error: glib::Error, access: FileAccess) -> FileAccessError {
    let message = error.message().to_owned();
    match error.kind::<gio::IOErrorEnum>() {
        Some(gio::IOErrorEnum::PermissionDenied) if access == FileAccess::Administrator => {
            FileAccessError::NotAuthorized
        }
        Some(gio::IOErrorEnum::NotSupported | gio::IOErrorEnum::NotMountableFile)
            if access == FileAccess::Administrator =>
        {
            FileAccessError::Unavailable(message)
        }
        Some(gio::IOErrorEnum::Exists) => FileAccessError::Exists(message),
        Some(gio::IOErrorEnum::Cancelled) => FileAccessError::Canceled,
        _ => FileAccessError::Failed(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_told_apart_by_code_in_any_language() {
        for message in ["Permission denied", "权限不足"] {
            assert_eq!(
                classify(
                    glib::Error::new(gio::IOErrorEnum::PermissionDenied, message),
                    FileAccess::Administrator
                ),
                FileAccessError::NotAuthorized
            );
            // 自己的一头没权限就是没权限。
            assert_eq!(
                classify(
                    glib::Error::new(gio::IOErrorEnum::PermissionDenied, message),
                    FileAccess::Own
                ),
                FileAccessError::Failed(message.to_owned())
            );
        }
        assert!(matches!(
            classify(
                glib::Error::new(gio::IOErrorEnum::NotSupported, "不支持"),
                FileAccess::Administrator
            ),
            FileAccessError::Unavailable(_)
        ));
        assert!(matches!(
            classify(
                glib::Error::new(gio::IOErrorEnum::Exists, "已存在"),
                FileAccess::Own
            ),
            FileAccessError::Exists(_)
        ));
        assert_eq!(
            classify(
                glib::Error::new(gio::IOErrorEnum::Cancelled, "已取消"),
                FileAccess::Administrator
            ),
            FileAccessError::Canceled
        );
    }

    #[test]
    fn each_side_gets_its_own_scheme() {
        let path = Path::new("/srv/a b/中");
        assert_eq!(
            admin_uri(path).as_deref(),
            Some("admin:///srv/a%20b/%E4%B8%AD")
        );
        assert_eq!(
            run_blocking(|| gio_file(path, FileAccess::Own).map(|file| file.uri().to_string())),
            Ok("file:///srv/a%20b/%E4%B8%AD".to_owned())
        );
    }

    /// GIO 对象只在 GIO 线程上用。
    fn run_blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(run_on_gio_thread(move |_| async move { work() }))
            .unwrap()
    }
}
