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
use std::path::PathBuf;
use std::time::SystemTime;

use gio::glib;
use gio::prelude::{FileEnumeratorExt, FileExtManual};

use crate::file_access::{
    classify, gio_file, modified_time, mount_admin_backend, FileAccess, FileAccessError,
};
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
pub async fn list_admin_directory(directory: PathBuf) -> Result<Vec<AdminEntry>, FileAccessError> {
    let classify = |error| classify(error, FileAccess::Administrator);
    run_on_gio_thread(move |_| async move {
        mount_admin_backend().await?;
        let children = gio_file(&directory, FileAccess::Administrator)?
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
    .map_err(|error| FileAccessError::Failed(error.to_string()))?
}

/// 以管理员身份把文件拷一份只读副本，给按路径读的代码（预览）和别的程序用。副本放在只有自己
/// 能进的运行目录里（内存里，不落盘，退出登录就没了），同一个文件再拷就换掉上一份。只读：
/// 在别的程序里改了也存不回原文件，一打开就看得出这是副本。
pub async fn read_only_copy_of_admin_file(source: PathBuf) -> Result<PathBuf, FileAccessError> {
    let failed = |error: io::Error| FileAccessError::Failed(error.to_string());
    let name = source
        .file_name()
        .ok_or_else(|| FileAccessError::Failed(format!("{} is not a file", source.display())))?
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
async fn copy_admin_file_out(source: PathBuf, destination: PathBuf) -> Result<(), FileAccessError> {
    run_on_gio_thread(move |_| async move {
        mount_admin_backend().await?;
        let (copied, _progress) = gio_file(&source, FileAccess::Administrator)?.copy_future(
            &gio::File::for_path(&destination),
            gio::FileCopyFlags::OVERWRITE | gio::FileCopyFlags::TARGET_DEFAULT_PERMS,
            glib::Priority::DEFAULT,
        );
        copied
            .await
            .map_err(|error| classify(error, FileAccess::Administrator))
    })
    .await
    .map_err(|error| FileAccessError::Failed(error.to_string()))?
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
        modified: modified_time(info),
        mode: info
            .has_attribute(gio::FILE_ATTRIBUTE_UNIX_MODE)
            .then(|| info.attribute_uint32(gio::FILE_ATTRIBUTE_UNIX_MODE)),
        owner: text(gio::FILE_ATTRIBUTE_OWNER_USER),
        group: text(gio::FILE_ATTRIBUTE_OWNER_GROUP),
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
    }
}
