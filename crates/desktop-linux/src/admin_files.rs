//! 以管理员身份读写本机的文件：经 GVfs 的 admin 后端（`admin:///路径`）。第一次用时 GVfs 经
//! pkexec 起一个 root 的 gvfsd-admin，桌面的 polkit 授权程序弹框；之后每个操作 GVfs 都问
//! polkit（授权约 5 分钟有效）。我们自己不以 root 运行，也不画密码框。
//!
//! 这个挂载只属于本进程（GVfs 的 MountPerClient），没有 FUSE 路径：按路径读文件的代码和别的
//! 程序都读不到，只能先拷一份出来（[`read_only_copy_of_admin_file`]）。

use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gio::glib;
use gio::prelude::{FileEnumeratorExt, FileExt, FileExtManual};
use thiserror::Error;

use crate::gio_runtime::run_on_gio_thread;

const LISTED_ATTRIBUTES: &str = "standard::name,standard::type,standard::is-symlink,\
standard::size,time::modified,unix::mode,owner::user,owner::group";

/// 以管理员身份列出来的一项。类型是跟随链接之后的（指向文件夹的链接算文件夹）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminEntry {
    pub name: OsString,
    pub kind: AdminEntryKind,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub mode: Option<u32>,
    pub owner: Option<String>,
    pub group: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminEntryKind {
    Directory,
    File,
    /// 指向的东西不在了的链接。
    BrokenSymlink,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AdminAccessError {
    /// 授权框被拒、被关掉，或者桌面里没有能弹框的授权程序。
    #[error("administrator access was not granted")]
    NotAuthorized,
    /// 系统的 GVfs 没有 admin 后端。
    #[error("administrator access needs the GVfs admin backend: {0}")]
    Unavailable(String),
    #[error("{0}")]
    Failed(String),
}

/// 地址栏里打的 `admin:///路径` 指的本机路径；别的地址不是。
pub fn admin_path_from_uri(text: &str) -> Option<PathBuf> {
    let rest = text
        .trim()
        .strip_prefix("admin://")
        .filter(|rest| rest.starts_with('/'))?;
    glib::filename_from_uri(&format!("file://{rest}"))
        .ok()
        .map(|(path, _)| path)
}

/// 以管理员身份列出 `directory` 里的东西（不排序、不滤隐藏，原样给出）。
pub async fn list_admin_directory(directory: PathBuf) -> Result<Vec<AdminEntry>, AdminAccessError> {
    run_on_gio_thread(move |_| async move {
        mount_admin_backend().await?;
        let children = admin_file(&directory)?
            .enumerate_children_future(
                LISTED_ATTRIBUTES,
                gio::FileQueryInfoFlags::NONE,
                glib::Priority::DEFAULT,
            )
            .await
            .map_err(classify)?;
        let mut entries = Vec::new();
        loop {
            let infos = children
                .next_files_future(256, glib::Priority::DEFAULT)
                .await
                .map_err(classify)?;
            if infos.is_empty() {
                return Ok(entries);
            }
            entries.extend(infos.iter().map(admin_entry));
        }
    })
    .await
    .map_err(|error| AdminAccessError::Failed(error.to_string()))?
}

/// 以管理员身份把文件拷一份只读副本，给按路径读的代码（预览）和别的程序用。副本放在只有自己
/// 能进的运行目录里（内存里，不落盘，退出登录就没了），同一个文件再拷就换掉上一份。只读：
/// 在别的程序里改了也存不回原文件，一打开就看得出这是副本。
pub async fn read_only_copy_of_admin_file(source: PathBuf) -> Result<PathBuf, AdminAccessError> {
    let failed = |error: io::Error| AdminAccessError::Failed(error.to_string());
    let name = source
        .file_name()
        .ok_or_else(|| AdminAccessError::Failed(format!("{} is not a file", source.display())))?
        .to_owned();
    let mut hasher = DefaultHasher::new();
    source.hash(&mut hasher);
    let folder = admin_copies_root()
        .map_err(failed)?
        .join(format!("{:016x}", hasher.finish()));
    tokio::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .await
        .map_err(failed)?;
    let copy = folder.join(name);
    match tokio::fs::remove_file(&copy).await {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(failed(error)),
        _ => {}
    }
    copy_admin_file_out(source, copy.clone()).await?;
    tokio::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o400))
        .await
        .map_err(failed)?;
    Ok(copy)
}

/// 清掉上次运行拷出来的副本（启动时）。
pub async fn remove_admin_file_copies() {
    let Ok(root) = admin_copies_root() else {
        return;
    };
    if let Err(error) = tokio::fs::remove_dir_all(&root).await {
        if error.kind() != io::ErrorKind::NotFound {
            tracing::warn!(%error, root = %root.display(), "could not remove old administrator copies");
        }
    }
}

/// 不退回 /tmp：那里可能在盘上，别的用户也看得到里面有什么。
fn admin_copies_root() -> io::Result<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(|runtime| PathBuf::from(runtime).join("bennu-admin-copies"))
        .ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is not set"))
}

/// 以管理员身份把文件 `source` 拷成本机的 `destination`（已有就覆盖）。新文件按我们自己的
/// 默认权限建，不带上 root 原来的权限。
async fn copy_admin_file_out(
    source: PathBuf,
    destination: PathBuf,
) -> Result<(), AdminAccessError> {
    run_on_gio_thread(move |_| async move {
        mount_admin_backend().await?;
        let (copied, _progress) = admin_file(&source)?.copy_future(
            &gio::File::for_path(&destination),
            gio::FileCopyFlags::OVERWRITE | gio::FileCopyFlags::TARGET_DEFAULT_PERMS,
            glib::Priority::DEFAULT,
        );
        copied.await.map_err(classify)
    })
    .await
    .map_err(|error| AdminAccessError::Failed(error.to_string()))?
}

/// admin 后端整个是一个挂载，挂一次就够；已经挂着算成功。只能在 GIO 线程上调用。
async fn mount_admin_backend() -> Result<(), AdminAccessError> {
    match gio::File::for_uri("admin:///")
        .mount_enclosing_volume_future(gio::MountMountFlags::NONE, None::<&gio::MountOperation>)
        .await
    {
        Err(error) if !error.matches(gio::IOErrorEnum::AlreadyMounted) => Err(classify(error)),
        _ => Ok(()),
    }
}

fn admin_uri(path: &Path) -> Option<String> {
    let uri = glib::filename_to_uri(path, None).ok()?;
    Some(format!("admin://{}", uri.strip_prefix("file://")?))
}

fn admin_file(path: &Path) -> Result<gio::File, AdminAccessError> {
    admin_uri(path)
        .map(|uri| gio::File::for_uri(&uri))
        .ok_or_else(|| AdminAccessError::Failed(format!("{} is not a local path", path.display())))
}

fn admin_entry(info: &gio::FileInfo) -> AdminEntry {
    let kind = match info.file_type() {
        gio::FileType::Directory => AdminEntryKind::Directory,
        gio::FileType::Regular => AdminEntryKind::File,
        // 跟随链接后还是链接：指向的东西不在了。
        gio::FileType::SymbolicLink => AdminEntryKind::BrokenSymlink,
        _ => AdminEntryKind::Other,
    };
    let text = |attribute: &str| {
        info.attribute_string(attribute)
            .map(String::from)
            .filter(|text| !text.is_empty())
    };
    AdminEntry {
        name: info.name().into_os_string(),
        kind,
        is_symlink: info.is_symlink(),
        size: u64::try_from(info.size()).unwrap_or(0),
        modified: info
            .has_attribute(gio::FILE_ATTRIBUTE_TIME_MODIFIED)
            .then(|| {
                UNIX_EPOCH
                    + Duration::from_secs(info.attribute_uint64(gio::FILE_ATTRIBUTE_TIME_MODIFIED))
            }),
        mode: info
            .has_attribute(gio::FILE_ATTRIBUTE_UNIX_MODE)
            .then(|| info.attribute_uint32(gio::FILE_ATTRIBUTE_UNIX_MODE)),
        owner: text(gio::FILE_ATTRIBUTE_OWNER_USER),
        group: text(gio::FILE_ATTRIBUTE_OWNER_GROUP),
    }
}

/// 拒绝授权、关掉授权框时 GVfs 报 PERMISSION_DENIED；没有 admin 后端时报 NOT_SUPPORTED。按错误码
/// 分，不看（按系统语言翻译过的）消息。
fn classify(error: glib::Error) -> AdminAccessError {
    match error.kind::<gio::IOErrorEnum>() {
        Some(gio::IOErrorEnum::PermissionDenied) => AdminAccessError::NotAuthorized,
        Some(gio::IOErrorEnum::NotSupported | gio::IOErrorEnum::NotMountableFile) => {
            AdminAccessError::Unavailable(error.message().to_owned())
        }
        _ => AdminAccessError::Failed(error.message().to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_admin_addresses_name_local_paths() {
        assert_eq!(
            admin_path_from_uri(" admin:///root/a%20b "),
            Some(PathBuf::from("/root/a b"))
        );
        assert_eq!(admin_path_from_uri("admin:///"), Some(PathBuf::from("/")));
        assert_eq!(admin_path_from_uri("file:///root"), None);
        assert_eq!(admin_path_from_uri("admin://host/root"), None);
        assert_eq!(
            admin_uri(Path::new("/srv/a b/中")).as_deref(),
            Some("admin:///srv/a%20b/%E4%B8%AD")
        );
    }

    #[test]
    fn refusals_and_a_missing_backend_are_told_apart_in_any_language() {
        for message in ["Permission denied", "权限不足"] {
            assert_eq!(
                classify(glib::Error::new(
                    gio::IOErrorEnum::PermissionDenied,
                    message
                )),
                AdminAccessError::NotAuthorized
            );
        }
        assert!(matches!(
            classify(glib::Error::new(gio::IOErrorEnum::NotSupported, "不支持")),
            AdminAccessError::Unavailable(_)
        ));
        assert!(matches!(
            classify(glib::Error::new(gio::IOErrorEnum::NotFound, "没有这个文件")),
            AdminAccessError::Failed(message) if message == "没有这个文件"
        ));
    }
}
