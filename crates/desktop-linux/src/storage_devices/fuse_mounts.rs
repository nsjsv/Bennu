use std::collections::HashMap;
use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;

use gio::glib::translate::{from_glib, from_glib_none, FromGlibPtrContainer};
use gio::glib::{self, Uri};
use gio_unix::{ffi, MountPoint};
use tokio::process::Command;

use crate::mount_users::programs_using;

use super::{
    gvfs_visibility_override, StorageDevice, StorageDeviceAccess, StorageDeviceError,
    StorageDeviceId, StorageDeviceMountState,
};

glib::wrapper! {
    struct UnixMount(Boxed<ffi::GUnixMountEntry>);

    match fn {
        copy => |entry| ffi::g_unix_mount_copy(entry.cast_mut()),
        free => |entry| ffi::g_unix_mount_free(entry),
    }
}

pub(super) struct FuseMount {
    identity: String,
    pub(super) path: PathBuf,
    filesystem_type: String,
}

pub(super) async fn load() -> Vec<FuseMount> {
    tokio::task::spawn_blocking(|| {
        let entries: Vec<UnixMount> = unsafe {
            FromGlibPtrContainer::from_glib_full(ffi::g_unix_mounts_get(ptr::null_mut()))
        };
        visible_mounts(&entries, &MountPoint::mount_points().0)
    })
    .await
    .expect("读取挂载表的任务没有取消入口")
}

fn visible_mounts(entries: &[UnixMount], fstab: &[MountPoint]) -> Vec<FuseMount> {
    let options: HashMap<_, _> = fstab
        .iter()
        .map(|point| {
            let visibility = point
                .options()
                .and_then(|text| gvfs_visibility_override(&text));
            (point.mount_path(), visibility)
        })
        .collect();
    let mut candidates = HashMap::new();
    for entry in entries {
        let path = entry.path();
        let kind = entry
            .fs_type()
            .to_bytes()
            .split(|byte| *byte == b'.')
            .next();
        if matches!(kind, Some(b"fuse" | b"fuseblk")) {
            candidates.insert(path, entry);
        } else {
            candidates.remove(path);
        }
    }
    candidates
        .into_values()
        .filter_map(|entry| entry.visible_fuse_mount(&options))
        .collect()
}

impl UnixMount {
    fn path(&self) -> &Path {
        let path = unsafe { CStr::from_ptr(ffi::g_unix_mount_get_mount_path(self.as_ptr())) };
        Path::new(OsStr::from_bytes(path.to_bytes()))
    }

    fn fs_type(&self) -> &CStr {
        unsafe { CStr::from_ptr(ffi::g_unix_mount_get_fs_type(self.as_ptr())) }
    }

    fn visible_fuse_mount(&self, options: &HashMap<PathBuf, Option<bool>>) -> Option<FuseMount> {
        let entry = self.as_ptr();
        let path = self.path();
        let visibility = options.get(path).copied().unwrap_or_else(|| {
            let text: Option<glib::GString> =
                unsafe { from_glib_none(ffi::g_unix_mount_get_options(entry)) };
            text.and_then(|text| gvfs_visibility_override(&text))
        });
        let visible = match visibility {
            Some(false) => false,
            Some(true) => unsafe { ffi::g_unix_mount_is_system_internal(entry) == 0 },
            None => unsafe { from_glib(ffi::g_unix_mount_guess_should_display(entry)) },
        };
        if !visible {
            return None;
        }
        let fs_type = self.fs_type();
        let source = unsafe { CStr::from_ptr(ffi::g_unix_mount_get_device_path(entry)) };
        let identity = format!(
            "{}:{}:{}",
            Uri::escape_bytes(fs_type.to_bytes(), None),
            Uri::escape_bytes(source.to_bytes(), None),
            Uri::escape_bytes(path.as_os_str().as_bytes(), Some("/")),
        );
        Some(FuseMount {
            identity,
            path: path.to_owned(),
            filesystem_type: fs_type.to_string_lossy().into_owned(),
        })
    }
}

impl From<FuseMount> for StorageDevice {
    fn from(mount: FuseMount) -> Self {
        Self {
            id: StorageDeviceId::FuseMount(mount.identity),
            uuid: None,
            label: glib::filename_display_basename(&mount.path).to_string(),
            device_path: None,
            filesystem_type: mount.filesystem_type,
            size_bytes: 0,
            mount_state: StorageDeviceMountState::Mounted(vec![mount.path]),
            access: StorageDeviceAccess::LocalFilesystem,
            is_removable: false,
            can_mount: false,
            can_unmount: true,
            can_eject: false,
            can_power_off: false,
            removal: None,
        }
    }
}

pub(super) async fn unmount(identity: String) -> Result<(), StorageDeviceError> {
    unmount_current(&identity, load().await, Command::new("umount")).await
}

async fn unmount_current(
    identity: &str,
    mounts: Vec<FuseMount>,
    mut command: Command,
) -> Result<(), StorageDeviceError> {
    let mount = mounts
        .into_iter()
        .find(|mount| mount.identity == identity)
        .ok_or(StorageDeviceError::ActionUnavailable("umount"))?;
    let path = mount.path;
    let output = match command.arg("--").arg(&path).output().await {
        Ok(output) => output,
        Err(source) => return Err(StorageDeviceError::UnmountIo { path, source }),
    };
    if !output.status.success() {
        let programs = programs_using(vec![path.clone()]).await;
        if !programs.is_empty() {
            return Err(StorageDeviceError::Busy { programs });
        }
        return Err(StorageDeviceError::UnmountFailed {
            path,
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
