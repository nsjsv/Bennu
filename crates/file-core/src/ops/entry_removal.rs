//! 连同里面的东西一起永久删除一项。

use std::io;
use std::path::Path;

use crate::mount_table::{parse_mount_table, MountTableEntry, PROC_SELF_MOUNTINFO};

/// 文件夹里（或它自己）挂着别的盘时不删：顺着挂载点删进去，丢的是另一块盘、另一台机器上的东西。
pub(crate) fn remove_entry_blocking(path: &Path) -> io::Result<()> {
    if !std::fs::symlink_metadata(path)?.is_dir() {
        return std::fs::remove_file(path);
    }
    let mounted = parse_mount_table(&std::fs::read(PROC_SELF_MOUNTINFO)?).mounts;
    // 挂载表里是真实路径，经链接走到的要先换过来。
    if let Some(mount_point) = mount_point_inside(&std::fs::canonicalize(path)?, &mounted) {
        return Err(io::Error::other(format!(
            "{mount_point:?} is mounted there; unmount it first"
        )));
    }
    std::fs::remove_dir_all(path)
}

fn mount_point_inside<'a>(directory: &Path, mounted: &'a [MountTableEntry]) -> Option<&'a Path> {
    mounted
        .iter()
        .map(|mount| mount.mount_point.as_path())
        .find(|mount_point| mount_point.starts_with(directory))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_with_a_disk_mounted_on_it_or_inside_it_is_not_deleted_through() {
        let mounted = parse_mount_table(
            b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
              2 1 8:2 / /home/me/server\\040files/data rw - fuse.sshfs host: rw\n",
        )
        .mounts;
        let inside = |directory: &str| mount_point_inside(Path::new(directory), &mounted);

        let data = Some(Path::new("/home/me/server files/data"));
        assert_eq!(inside("/home/me/server files"), data);
        assert_eq!(inside("/home/me/server files/data"), data);
        assert_eq!(inside("/home/me/server files/data/inner"), None);
        assert_eq!(inside("/home/me/server"), None);
    }

    #[test]
    fn a_folder_goes_with_everything_in_it_and_a_link_to_a_folder_goes_alone() {
        let here = tempfile::tempdir().unwrap();
        let folder = here.path().join("folder");
        std::fs::create_dir_all(folder.join("inner")).unwrap();
        std::fs::write(folder.join("inner/file"), b"x").unwrap();
        let link = here.path().join("link");
        std::os::unix::fs::symlink(&folder, &link).unwrap();

        remove_entry_blocking(&link).unwrap();
        assert!(folder.join("inner/file").exists());
        remove_entry_blocking(&folder).unwrap();
        assert!(!folder.exists());
    }
}
