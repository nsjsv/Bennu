use std::fs;

use gio::glib::translate::{FromGlibContainer, ToGlibPtr};

use super::*;
use crate::storage_devices::merge_storage_devices;

fn mounts(mountinfo: &[u8], fstab: &str) -> Vec<FuseMount> {
    let directory = tempfile::tempdir().unwrap();
    let table = directory.path().join("mountinfo");
    let configuration = directory.path().join("fstab");
    fs::write(&table, mountinfo).unwrap();
    fs::write(&configuration, fstab).unwrap();
    let mut count = 0;
    let entries: Vec<UnixMount> = unsafe {
        let entries =
            ffi::g_unix_mounts_get_from_file(table.to_glib_none().0, ptr::null_mut(), &mut count);
        FromGlibContainer::from_glib_full_num(entries, count)
    };
    let points: Vec<MountPoint> = unsafe {
        let points = ffi::g_unix_mount_points_get_from_file(
            configuration.to_glib_none().0,
            ptr::null_mut(),
            &mut count,
        );
        FromGlibContainer::from_glib_full_num(points, count)
    };
    visible_mounts(&entries, &points)
}

#[test]
fn user_mounts_are_local_and_fstab_only_overrides_the_matching_place() {
    let home = glib::home_dir();
    let table = format!(
        "1 0 0:1 / / rw - fuse root rw\n\
         2 1 0:2 / /boot rw - fuse boot rw\n\
         3 1 0:3 / /snap/x ro - fuse snap ro\n\
         4 1 0:4 / {}/Cloud rw - fuse.rclone cloud: rw\n\
         5 1 0:5 / /run/media/{}/Remote rw - fuse.sshfs host: rw\n\
         6 1 0:6 / /media/Archive ro - fuse.apfs-fuse /dev/test ro\n\
         7 1 0:7 / /srv/shared rw - fuse cloud: rw\n\
         8 1 0:8 / /srv/other rw - fuse cloud: rw\n\
         9 1 0:9 / /media/Private rw - fuseblk /dev/test rw\n\
         10 1 0:10 / /media/.hidden rw - fuse hidden rw\n\
         11 1 0:11 / /media/portal rw - fuse.portal portal rw\n\
         12 1 0:12 /sub /media/bind rw - fuse source rw\n\
         13 1 0:13 / /media/hidden-block rw - ext4 /dev/test rw\n",
        home.display(),
        glib::user_name().to_string_lossy(),
    );
    let mounts = mounts(
        table.as_bytes(),
        "cloud: /srv/shared fuse defaults,x-gvfs-show 0 0\n\
         /dev/test /media/Private fuseblk defaults,x-gvfs-hide 0 0\n\
         portal /media/portal fuse.portal x-gvfs-show 0 0\n",
    );
    let refused = |why: &str| vec![Err(StorageDeviceError::Refused(why.to_owned()))];
    let snapshot = merge_storage_devices(refused("no bus"), refused("no volumes"), mounts);
    let labels: Vec<_> = snapshot
        .devices
        .iter()
        .map(|device| device.label.as_str())
        .collect();
    assert_eq!(labels, ["Archive", "Cloud", "Remote", "shared"]);
    for device in snapshot.devices {
        assert_eq!(device.access, StorageDeviceAccess::LocalFilesystem);
        assert!(device.is_mounted() && device.can_unmount);
        assert!(!device.can_mount && device.removal.is_none());
    }
}

#[test]
fn existing_volumes_own_all_their_mount_points_and_only_the_top_mount_counts() {
    let table = b"1 0 0:1 / /media/disk rw - fuseblk /dev/test rw\n\
                  2 1 0:2 / /media/camera rw - fuse camera rw\n\
                  3 1 0:3 / /media/covered rw - fuse lower rw\n\
                  4 1 0:4 / /media/covered rw - tmpfs tmpfs rw\n\
                  5 1 0:5 / /media/extra rw - fuse.lower lower rw\n\
                  6 1 0:6 / /media/extra rw - fuse.upper upper rw\n";
    let mut listed = mounts(table, "");
    let mut claimed = |path: &str| {
        let index = listed
            .iter()
            .position(|mount| mount.path == Path::new(path))
            .unwrap();
        StorageDevice::from(listed.swap_remove(index))
    };
    let mut disk = claimed("/media/disk");
    disk.id = StorageDeviceId::new("disk");
    disk.mount_state =
        StorageDeviceMountState::Mounted(vec!["/mnt/first".into(), "/media/disk".into()]);
    let mut camera = claimed("/media/camera");
    camera.id = StorageDeviceId::GvfsVolume("camera".into());
    let snapshot = merge_storage_devices(vec![Ok(disk)], vec![Ok(camera)], mounts(table, ""));
    assert_eq!(snapshot.devices.len(), 3);
    assert!(snapshot
        .devices
        .iter()
        .any(|device| device.filesystem_type == "fuse.upper"));
}

#[tokio::test]
async fn unmount_uses_one_raw_path_argument_and_rejects_a_replaced_mount() {
    let table = b"1 0 0:1 / /media/remote\\040;\xff rw - fuse.sshfs host: rw\n";
    let identity = mounts(table, "").pop().unwrap().identity;
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            "test \"$#\" = 2 && test \"$1\" = -- && test \"$2\" = \"$EXPECTED\"",
            "umount",
        ])
        .env("EXPECTED", OsStr::from_bytes(b"/media/remote ;\xff"));
    unmount_current(&identity, mounts(table, ""), command)
        .await
        .unwrap();

    let replaced = mounts(
        b"2 0 0:2 / /media/remote\\040;\xff rw - fuse.sshfs other: rw\n",
        "",
    );
    let error = unmount_current(&identity, replaced, Command::new("true"))
        .await
        .unwrap_err();
    assert!(matches!(error, StorageDeviceError::ActionUnavailable(_)));
}

#[tokio::test]
async fn busy_mount_keeps_the_command_failure_and_the_path() {
    let table = b"1 0 0:1 / /media/busy rw - fuse disk rw\n";
    let identity = mounts(table, "").pop().unwrap().identity;
    let mut command = Command::new("sh");
    command.args(["-c", "echo busy >&2; exit 32", "umount"]);
    let failure = unmount_current(&identity, mounts(table, ""), command)
        .await
        .unwrap_err();
    let StorageDeviceError::UnmountFailed {
        path,
        status,
        stderr,
    } = failure
    else {
        panic!("{failure}");
    };
    assert_eq!(path, Path::new("/media/busy"));
    assert_eq!(status.code(), Some(32));
    assert_eq!(stderr, "busy");
}
