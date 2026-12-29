//! 整个换掉一个小文件（设置、动作、正在改的文章）：先在同一个文件夹里写好、落盘，再一步换上去。写到一半断电、
//! 盘满、被杀，原来的都还在，不会剩一个空的或半截的文件。

use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

use crate::ops::carry_over_attributes_and_access;

/// 写好、落了盘的临时文件，在 `folder` 里，名字是 `.tmpXXXXXX`、只有自己能读。不换上去的话丢掉它就删掉了。
pub fn temporary_file_in(folder: &Path, content: impl AsRef<[u8]>) -> io::Result<NamedTempFile> {
    let mut temporary = NamedTempFile::new_in(folder)?;
    temporary.write_all(content.as_ref())?;
    temporary.as_file().sync_all()?;
    Ok(temporary)
}

/// 权限、标签照原来的；原来没有这个文件时只有自己能读。
pub fn replace_whole_file(path: &Path, content: impl AsRef<[u8]>) -> io::Result<()> {
    let real = followed_path(path)?;
    let folder = real.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let content = content.as_ref();
    let temporary = temporary_file_in(folder, content)?;
    let original = match std::fs::metadata(&real) {
        Ok(original) => Some(original),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if let Some(original) = original {
        if loses_identity(&original, &temporary.as_file().metadata()?) {
            return overwrite(&real, content, temporary);
        }
        carry_over_attributes_and_access(&real, temporary.path())?;
    }
    temporary.persist(&real)?;
    Ok(())
}

/// 换上新文件会丢东西：还有别的名字指着它（那些名字就还是旧内容），或者是别人的、别的组的（换上去成了自己的）。
fn loses_identity(original: &Metadata, replacement: &Metadata) -> bool {
    original.nlink() > 1
        || (original.uid(), original.gid()) != (replacement.uid(), replacement.gid())
}

/// 就在原来的文件里改写。`whole` 是已经落了盘的一整份：改写到一半断了、写不下，它还在旁边，错误里说在哪。
fn overwrite(real: &Path, content: &[u8], whole: NamedTempFile) -> io::Result<()> {
    let written = OpenOptions::new()
        .write(true)
        .open(real)
        .map_err(|error| (error, false))
        .and_then(|file| write_over(file, content).map_err(|error| (error, true)));
    match written {
        Ok(()) => Ok(()),
        // 还没动过原来的，这一份用不着。
        Err((error, false)) => Err(error),
        Err((error, true)) => {
            let (_, kept) = whole.keep()?;
            // 不带原来的分类：照着分类说原因的地方会把它在哪丢掉。
            Err(io::Error::other(format!(
                "{error} (the new content is in {})",
                kept.display()
            )))
        }
    }
}

fn write_over(mut file: File, content: &[u8]) -> io::Result<()> {
    file.write_all(content)?;
    file.set_len(content.len() as u64)?;
    file.sync_all()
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

    /// 一个文件有两个名字：改完两个名字都是新内容，变短了后面不剩旧的，也不多出文件。
    #[test]
    fn every_name_of_a_file_shows_the_new_content() {
        let folder = tempfile::tempdir().unwrap();
        let (first, second) = (folder.path().join("a.md"), folder.path().join("b.md"));
        std::fs::write(&first, "a much longer text before").unwrap();
        std::fs::hard_link(&first, &second).unwrap();

        replace_whole_file(&first, "after").unwrap();

        assert_eq!(std::fs::read_to_string(&first).unwrap(), "after");
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "after");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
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
