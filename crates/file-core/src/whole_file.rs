//! 整个换掉一个小文件（设置、动作）：先在同一个文件夹里写好、落盘，再一步换上去。写到一半断电、盘满、
//! 被杀，原来的都还在，不会剩一个空的或半截的文件。

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

use crate::ops::carry_over_attributes_and_access;

/// 写好、落了盘的临时文件，在 `folder` 里，名字是 `.tmpXXXXXX`、只有自己能读。不换上去的话丢掉它就删掉了。
pub fn temporary_file_in(folder: &Path, content: &str) -> io::Result<NamedTempFile> {
    let mut temporary = NamedTempFile::new_in(folder)?;
    temporary.write_all(content.as_bytes())?;
    temporary.as_file().sync_all()?;
    Ok(temporary)
}

/// 权限、标签照原来的；原来没有这个文件时只有自己能读。
pub fn replace_whole_file(path: &Path, content: &str) -> io::Result<()> {
    let real = followed_path(path)?;
    let folder = real.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let temporary = temporary_file_in(folder, content)?;
    if real.try_exists()? {
        carry_over_attributes_and_access(&real, temporary.path())?;
    }
    temporary.persist(&real)?;
    Ok(())
}

/// 符号链接（dotfiles 管理工具常这么做）指着的那个文件：要换的是它，链接留着。
pub fn followed_path(path: &Path) -> io::Result<PathBuf> {
    match std::fs::canonicalize(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path.to_path_buf()),
        followed => followed,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn replacing_keeps_the_link_the_mode_and_the_tags_and_leaves_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().join("dotfiles/config.toml");
        std::fs::create_dir(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "before").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        xattr::set(&real, "user.xdg.tags", b"work").unwrap();
        let link = folder.path().join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        replace_whole_file(&link, "after").unwrap();

        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "after");
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        let tags = xattr::get(&real, "user.xdg.tags").unwrap();
        assert_eq!(tags.as_deref(), Some(b"work".as_slice()));
        assert_eq!(
            std::fs::read_dir(real.parent().unwrap()).unwrap().count(),
            1
        );
    }

    /// 写不成的时候（这里是文件夹不让写）原来的内容还在。
    #[test]
    fn a_failed_write_leaves_the_old_content() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.toml");
        std::fs::write(&path, "before").unwrap();
        let locked = std::fs::Permissions::from_mode(0o500);
        std::fs::set_permissions(folder.path(), locked).unwrap();

        let written = replace_whole_file(&path, "after");

        std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        // 以 root 跑时拦不住写。
        let expected = if written.is_err() { "before" } else { "after" };
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    }
}
