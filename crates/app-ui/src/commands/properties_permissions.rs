//! 改权限：选中的几个，或者连里面的一起。

use bennu_localization::io_error_text;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use file_core::FileKind;
use rustix::fs::{fstat, open, FileType, Mode, OFlags, Stat};

use crate::model::{
    FilePropertiesIdentity, FilePropertiesPermissionBaseline, FilePropertiesPermissionWriteOutcome,
    FilePropertiesPermissions, PermissionBatchOutcome, PermissionChange,
};

use super::FilePropertiesPermissionTargets;

/// 打开着的就是这一项本身，不跟着链接走：看过以后换成了别的东西，也不会改到别处去。
struct OpenedItem {
    descriptor: OwnedFd,
    status: Stat,
}

impl OpenedItem {
    fn open(path: &Path) -> io::Result<Self> {
        let flags = OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        let descriptor = open(path, flags, Mode::empty())?;
        let status = fstat(&descriptor)?;
        Ok(Self { descriptor, status })
    }

    fn file_type(&self) -> FileType {
        FileType::from_raw_mode(self.status.st_mode)
    }

    fn permissions(&self) -> FilePropertiesPermissions {
        FilePropertiesPermissions::from_mode(self.status.st_mode)
    }

    fn set_permissions(&self, permissions: FilePropertiesPermissions) -> io::Result<()> {
        // 只为了改权限打开的描述符不能直接 chmod。
        let path = format!("/proc/self/fd/{}", self.descriptor.as_raw_fd());
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(permissions.mode()))
    }

    /// 照它现在的权限改，不拿打开窗口时看到的写回去：中间别的程序改过的留着。
    fn change_permissions(&self, change: PermissionChange) -> io::Result<()> {
        self.set_permissions(self.permissions().changed(change))
    }
}

pub(super) async fn set_file_properties_permissions(
    targets: FilePropertiesPermissionTargets,
    change: PermissionChange,
) -> Result<FilePropertiesPermissionWriteOutcome, String> {
    tokio::task::spawn_blocking(move || match targets {
        FilePropertiesPermissionTargets::Single(path) => write_single_permissions(&path, change)
            .map(FilePropertiesPermissionWriteOutcome::Single)
            .map_err(|error| io_error_text(&error)),
        FilePropertiesPermissionTargets::TargetSet(baselines) => {
            Ok(FilePropertiesPermissionWriteOutcome::Batch(
                write_file_properties_target_set_permissions(baselines, change),
            ))
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

pub(super) async fn apply_file_properties_permissions_to_enclosed_items(
    folder: PathBuf,
    permissions: FilePropertiesPermissions,
) -> PermissionBatchOutcome {
    tokio::task::spawn_blocking(move || {
        let mut outcome = PermissionBatchOutcome::default();
        write_permissions_with_enclosed(&folder, permissions, &mut outcome);
        outcome
    })
    .await
    .expect("改权限不会崩")
}

pub(super) fn metadata_permissions(metadata: &std::fs::Metadata) -> FilePropertiesPermissions {
    FilePropertiesPermissions::from_mode(metadata.permissions().mode())
}

/// 返回真正改成了什么：有的位系统不让设，会悄悄去掉。
fn write_single_permissions(
    path: &Path,
    change: PermissionChange,
) -> io::Result<FilePropertiesPermissions> {
    let item = OpenedItem::open(path)?;
    item.change_permissions(change)?;
    Ok(FilePropertiesPermissions::from_mode(
        fstat(&item.descriptor)?.st_mode,
    ))
}

pub(super) fn write_file_properties_target_set_permissions(
    baselines: Vec<FilePropertiesPermissionBaseline>,
    change: PermissionChange,
) -> PermissionBatchOutcome {
    let mut outcome = PermissionBatchOutcome::default();
    for baseline in baselines {
        let written = write_verified_permissions(&baseline, change);
        outcome.record(&baseline.path, written);
    }
    outcome
}

fn write_verified_permissions(
    baseline: &FilePropertiesPermissionBaseline,
    change: PermissionChange,
) -> Result<(), String> {
    let item = OpenedItem::open(&baseline.path).map_err(|error| io_error_text(&error))?;
    let kind = match item.file_type() {
        FileType::RegularFile => FileKind::File,
        FileType::Directory => FileKind::Directory,
        FileType::Symlink => FileKind::Symlink,
        _ => FileKind::Other,
    };
    let identity = FilePropertiesIdentity {
        device: item.status.st_dev,
        inode: item.status.st_ino,
        kind,
    };
    if identity != baseline.identity {
        return Err(tr!("Another item has taken its place"));
    }
    item.change_permissions(change)
        .map_err(|error| io_error_text(&error))
}

/// 这一项和它里面的都改；改不了的记下来，接着改别的。链接没有自己的权限，跳过。
pub(super) fn write_permissions_with_enclosed(
    path: &Path,
    permissions: FilePropertiesPermissions,
    outcome: &mut PermissionBatchOutcome,
) {
    let item = match OpenedItem::open(path) {
        Ok(item) => item,
        Err(error) => return outcome.record(path, Err(io_error_text(&error))),
    };
    let written = match item.file_type() {
        FileType::Symlink => return,
        FileType::Directory => write_folder_permissions(path, &item, permissions, outcome),
        _ => item.set_permissions(permissions.for_enclosed_file(item.permissions())),
    };
    outcome.record(path, written.map_err(|error| io_error_text(&error)));
}

/// 改完还进得去的先改再进去（原来进不去的文件夹也就修好了），改完进不去的先进去再改。
fn write_folder_permissions(
    path: &Path,
    folder: &OpenedItem,
    permissions: FilePropertiesPermissions,
    outcome: &mut PermissionBatchOutcome,
) -> io::Result<()> {
    if permissions.owner_can_enter() {
        folder.set_permissions(permissions)?;
        write_enclosed_permissions(path, permissions, outcome)
    } else {
        write_enclosed_permissions(path, permissions, outcome)?;
        folder.set_permissions(permissions)
    }
}

fn write_enclosed_permissions(
    folder: &Path,
    permissions: FilePropertiesPermissions,
    outcome: &mut PermissionBatchOutcome,
) -> io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        write_permissions_with_enclosed(&entry?.path(), permissions, outcome);
    }
    Ok(())
}
