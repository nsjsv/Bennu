//! 改权限：选中的几个，或者连里面的一起。

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use file_core::FileKind;

use crate::model::{
    FilePropertiesPermissionBaseline, FilePropertiesPermissionWriteOutcome,
    FilePropertiesPermissions, PermissionBatchOutcome, PermissionBatchPathFailure,
};

use super::FilePropertiesPermissionTargets;

pub(super) async fn set_file_properties_permissions(
    targets: FilePropertiesPermissionTargets,
    permissions: FilePropertiesPermissions,
) -> Result<FilePropertiesPermissionWriteOutcome, String> {
    tokio::task::spawn_blocking(move || match targets {
        FilePropertiesPermissionTargets::Single(path) => {
            write_file_properties_permissions(path, permissions)
                .map(FilePropertiesPermissionWriteOutcome::Single)
        }
        FilePropertiesPermissionTargets::TargetSet(baselines) => {
            Ok(FilePropertiesPermissionWriteOutcome::Batch(
                write_file_properties_target_set_permissions(baselines, permissions),
            ))
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

pub(super) async fn apply_file_properties_permissions_to_enclosed_items(
    path: PathBuf,
    permissions: FilePropertiesPermissions,
) -> Result<FilePropertiesPermissions, String> {
    tokio::task::spawn_blocking(move || {
        write_file_properties_permissions_to_enclosed_items(path, permissions)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(unix)]
pub(super) fn metadata_properties_permissions(
    metadata: &std::fs::Metadata,
    is_symlink: bool,
) -> Option<FilePropertiesPermissions> {
    (!is_symlink).then(|| FilePropertiesPermissions::from_mode(metadata.permissions().mode()))
}

#[cfg(not(unix))]
pub(super) fn metadata_properties_permissions(
    _metadata: &std::fs::Metadata,
    _is_symlink: bool,
) -> Option<FilePropertiesPermissions> {
    None
}

#[cfg(unix)]
fn write_file_properties_permissions(
    path: PathBuf,
    permissions: FilePropertiesPermissions,
) -> Result<FilePropertiesPermissions, String> {
    let metadata = std::fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
    if metadata.file_type().is_symlink() {
        return Err("symbolic link permissions cannot be changed".to_owned());
    }

    let mut fs_permissions = metadata.permissions();
    fs_permissions.set_mode(permissions.mode());
    std::fs::set_permissions(&path, fs_permissions).map_err(|error| error.to_string())?;

    let refreshed = std::fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
    Ok(FilePropertiesPermissions::from_mode(
        refreshed.permissions().mode(),
    ))
}

#[cfg(unix)]
pub(super) fn write_file_properties_target_set_permissions(
    baselines: Vec<FilePropertiesPermissionBaseline>,
    permissions: FilePropertiesPermissions,
) -> PermissionBatchOutcome {
    let mut succeeded_paths = Vec::new();
    let mut failures = Vec::new();
    for baseline in baselines {
        match write_verified_file_properties_permissions(&baseline, permissions) {
            Ok(()) => succeeded_paths.push(baseline.path),
            Err(error) => failures.push(PermissionBatchPathFailure {
                path: baseline.path,
                error,
            }),
        }
    }
    PermissionBatchOutcome {
        succeeded_paths,
        failures,
    }
}

#[cfg(unix)]
fn write_verified_file_properties_permissions(
    baseline: &FilePropertiesPermissionBaseline,
    permissions: FilePropertiesPermissions,
) -> Result<(), String> {
    use rustix::fs::{fstat, open, FileType, Mode, OFlags};
    use std::os::fd::AsRawFd;

    let descriptor = open(
        &baseline.path,
        OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|error| format!("could not open target without following links: {error}"))?;
    let status = fstat(&descriptor)
        .map_err(|error| format!("could not verify opened target identity: {error}"))?;
    let opened_kind = match FileType::from_raw_mode(status.st_mode) {
        FileType::RegularFile => FileKind::File,
        FileType::Directory => FileKind::Directory,
        FileType::Symlink => FileKind::Symlink,
        _ => FileKind::Other,
    };
    if status.st_dev != baseline.identity.device
        || status.st_ino != baseline.identity.inode
        || opened_kind != baseline.identity.kind
    {
        return Err("target identity changed before permission update".to_owned());
    }
    let current_permissions = FilePropertiesPermissions::from_mode(status.st_mode as u32);
    if current_permissions != baseline.permissions {
        return Err("target permissions changed before permission update".to_owned());
    }
    let descriptor_path = PathBuf::from(format!("/proc/self/fd/{}", descriptor.as_raw_fd()));
    std::fs::set_permissions(
        descriptor_path,
        std::fs::Permissions::from_mode(permissions.mode()),
    )
    .map_err(|error| format!("could not set permissions: {error}"))?;
    Ok(())
}

#[cfg(not(unix))]
pub(super) fn write_file_properties_target_set_permissions(
    baselines: Vec<FilePropertiesPermissionBaseline>,
    _permissions: FilePropertiesPermissions,
) -> PermissionBatchOutcome {
    PermissionBatchOutcome {
        succeeded_paths: Vec::new(),
        failures: baselines
            .into_iter()
            .map(|baseline| PermissionBatchPathFailure {
                path: baseline.path,
                error: "permission editing is only available on Unix filesystems".to_owned(),
            })
            .collect(),
    }
}

#[cfg(unix)]
pub(super) fn write_file_properties_permissions_to_enclosed_items(
    path: PathBuf,
    permissions: FilePropertiesPermissions,
) -> Result<FilePropertiesPermissions, String> {
    let metadata = std::fs::symlink_metadata(&path)
        .map_err(|error| format!("could not inspect {:?}: {error}", path))?;
    if metadata.file_type().is_symlink() {
        return Err(format!(
            "could not apply permissions to enclosed items for {:?}: symbolic links are not directories",
            path
        ));
    }
    if !metadata.file_type().is_dir() {
        return Err(format!(
            "could not apply permissions to enclosed items for {:?}: item is not a folder",
            path
        ));
    }

    write_permissions_postorder(&path, permissions)?;
    let refreshed = std::fs::symlink_metadata(&path)
        .map_err(|error| format!("could not refresh permissions for {:?}: {error}", path))?;
    Ok(FilePropertiesPermissions::from_mode(
        refreshed.permissions().mode(),
    ))
}

#[cfg(unix)]
fn write_permissions_postorder(
    path: &Path,
    permissions: FilePropertiesPermissions,
) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect {:?}: {error}", path))?;
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        return Ok(());
    }

    if file_type.is_dir() {
        for entry in std::fs::read_dir(path)
            .map_err(|error| format!("could not list folder {:?}: {error}", path))?
        {
            let entry = entry
                .map_err(|error| format!("could not read entry in folder {:?}: {error}", path))?;
            write_permissions_postorder(&entry.path(), permissions)?;
        }
    }

    let mut fs_permissions = metadata.permissions();
    fs_permissions.set_mode(permissions.mode());
    std::fs::set_permissions(path, fs_permissions)
        .map_err(|error| format!("could not set permissions for {:?}: {error}", path))
}

#[cfg(not(unix))]
fn write_file_properties_permissions(
    _path: PathBuf,
    _permissions: FilePropertiesPermissions,
) -> Result<FilePropertiesPermissions, String> {
    Err("permission editing is only available on Unix filesystems".to_owned())
}

#[cfg(not(unix))]
pub(super) fn write_file_properties_permissions_to_enclosed_items(
    _path: PathBuf,
    _permissions: FilePropertiesPermissions,
) -> Result<FilePropertiesPermissions, String> {
    Err("permission editing is only available on Unix filesystems".to_owned())
}
