//! 7z 失败是不是因为密码：整包解压、单独解成员、列目录、检查共用。

use std::path::Path;

use crate::FileError;

/// 要密码、密码不对时 7z 只有两种说法：错误里的 `Wrong password`；没给密码时停下来等着输，标准输出上
/// 单独一行 `Enter password`。别处的 password、encrypted 不算：列目录时每个文件都有一行 `Encrypted = -`，
/// 坏了的文件自己也可以叫 `password.txt`。
pub(crate) fn seven_zip_password_error(
    stdout: &str,
    stderr: &str,
    password_provided: bool,
    archive: &Path,
) -> Option<FileError> {
    let asked = stdout
        .lines()
        .any(|line| line.starts_with("Enter password"));
    if !asked && !stderr.contains("Wrong password") {
        return None;
    }
    let path = archive.to_path_buf();
    Some(match password_provided {
        true => FileError::ArchiveInvalidPassword { path },
        false => FileError::ArchivePasswordRequired { path },
    })
}
