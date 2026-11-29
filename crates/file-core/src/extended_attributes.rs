//! 文件自己的用户扩展属性（标签、文件夹样式都存在这里）：改名、移动跟着文件走，不多出文件。读写都跟着
//! 符号链接：链接本身放不了用户属性，属性属于它指向的文件。

use std::io;
use std::path::Path;

/// 读写扩展属性失败的原因，界面按它说清楚为什么改不了。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttributeAccessError {
    /// 文件系统不支持用户扩展属性：FAT/exFAT U 盘、多数网络共享。
    Unsupported,
    /// 没有写权限、只读挂载，或者别人的文件。
    PermissionDenied,
    /// 文件系统给扩展属性的空间放不下（ext4 一个文件所有属性合起来通常只有 4 KiB）。
    TooLarge,
    Missing,
    Other(String),
}

impl AttributeAccessError {
    fn from_io(error: &io::Error) -> Self {
        match error.raw_os_error() {
            Some(libc::ENOTSUP) => Self::Unsupported,
            Some(libc::EPERM | libc::EACCES | libc::EROFS) => Self::PermissionDenied,
            Some(libc::E2BIG | libc::ENOSPC | libc::ERANGE | libc::EDQUOT) => Self::TooLarge,
            Some(libc::ENOENT | libc::ENOTDIR) => Self::Missing,
            _ => Self::Other(error.to_string()),
        }
    }
}

pub(crate) fn read_attribute(
    path: &Path,
    attribute: &str,
) -> Result<Option<Vec<u8>>, AttributeAccessError> {
    xattr::get_deref(path, attribute).map_err(|error| AttributeAccessError::from_io(&error))
}

/// 空了就删掉属性，而不是留一个空串。
pub(crate) fn write_attribute(
    path: &Path,
    attribute: &str,
    value: Option<&[u8]>,
) -> Result<(), AttributeAccessError> {
    let written = match value {
        Some(bytes) => xattr::set_deref(path, attribute, bytes),
        None => match xattr::remove_deref(path, attribute) {
            Err(error) if error.raw_os_error() == Some(libc::ENODATA) => Ok(()),
            outcome => outcome,
        },
    };
    written.map_err(|error| AttributeAccessError::from_io(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_systems_without_user_attributes_are_named_as_such() {
        for (errno, expected) in [
            (libc::ENOTSUP, AttributeAccessError::Unsupported),
            (libc::EACCES, AttributeAccessError::PermissionDenied),
            (libc::EROFS, AttributeAccessError::PermissionDenied),
            (libc::E2BIG, AttributeAccessError::TooLarge),
            (libc::ENOSPC, AttributeAccessError::TooLarge),
        ] {
            assert_eq!(
                AttributeAccessError::from_io(&io::Error::from_raw_os_error(errno)),
                expected
            );
        }
    }
}
