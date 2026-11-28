//! 文件标签：存在文件自己的扩展属性 `user.xdg.tags` 里，逗号分隔。这是 freedesktop 通用扩展属性
//! 的约定，KDE 的文件元数据库和 Flux 读写的都是它，所以三边互认；改名、移动时属性跟着文件走。
//! 界面、搜索索引里的标签都是从这里读出来的副本，改标签只写文件。

use std::io;
use std::path::{Path, PathBuf};

pub const TAGS_ATTRIBUTE: &str = "user.xdg.tags";

/// 一个标签名最多这么多字节：ext4 一个文件所有扩展属性合起来只有一个块（通常 4 KiB）。
const MAX_TAG_NAME_BYTES: usize = 255;

/// 合法的标签名：去掉首尾空白、非空、不含逗号（分隔符）和控制字符。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TagName(Box<str>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagNameError {
    Empty,
    ContainsComma,
    ContainsControl,
    TooLong,
}

impl TagName {
    pub fn parse(input: &str) -> Result<Self, TagNameError> {
        let name = input.trim();
        if name.is_empty() {
            return Err(TagNameError::Empty);
        }
        if name.contains(',') {
            return Err(TagNameError::ContainsComma);
        }
        if name.chars().any(char::is_control) {
            return Err(TagNameError::ContainsControl);
        }
        if name.len() > MAX_TAG_NAME_BYTES {
            return Err(TagNameError::TooLong);
        }
        Ok(Self(name.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn key(&self) -> String {
        tag_key(&self.0)
    }
}

/// 比较、去重、筛选用的写法：别的程序写的「Work」和我们的「work」是同一个标签。
pub fn tag_key(name: &str) -> String {
    name.to_lowercase()
}

/// 属性值读成的样子：认得的标签，加上认不得、写回时必须原样带上的项（别的程序写的控制字符、
/// 过长的名字、不是 UTF-8 的字节）。
#[derive(Debug, Default, PartialEq, Eq)]
struct TagsValue {
    tags: Vec<TagName>,
    foreign: Vec<Vec<u8>>,
}

impl TagsValue {
    fn parse(bytes: &[u8]) -> Self {
        let mut value = Self::default();
        for item in bytes.split(|byte| *byte == b',') {
            let parsed = std::str::from_utf8(item)
                .ok()
                .map(|text| (text.trim().is_empty(), TagName::parse(text)));
            match parsed {
                Some((true, _)) => {}
                Some((false, Ok(tag))) => {
                    if !value.contains(&tag) {
                        value.tags.push(tag);
                    }
                }
                Some((false, Err(_))) | None => value.foreign.push(item.to_vec()),
            }
        }
        value
    }

    fn contains(&self, tag: &TagName) -> bool {
        let key = tag.key();
        self.tags.iter().any(|known| known.key() == key)
    }

    /// 空了返回 None：属性该删掉，而不是留一个空串。
    fn format(&self) -> Option<Vec<u8>> {
        let items = self
            .tags
            .iter()
            .map(|tag| tag.as_str().as_bytes())
            .chain(self.foreign.iter().map(Vec::as_slice))
            .collect::<Vec<_>>();
        (!items.is_empty()).then(|| items.join(&b","[..]))
    }

    fn apply(&mut self, change: &TagChange) {
        let removed = change.remove.iter().map(TagName::key).collect::<Vec<_>>();
        self.tags.retain(|tag| !removed.contains(&tag.key()));
        for tag in &change.add {
            if !self.contains(tag) {
                self.tags.push(tag.clone());
            }
        }
    }
}

/// 读写标签失败的原因，界面按它说清楚为什么改不了。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagAccessError {
    /// 文件系统不支持用户扩展属性：FAT/exFAT U 盘、多数网络共享。
    Unsupported,
    /// 没有写权限、只读挂载，或者别人的文件。
    PermissionDenied,
    /// 标签太多，文件系统给扩展属性的空间放不下。
    TooLarge,
    Missing,
    Other(String),
}

impl TagAccessError {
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

/// 跟着符号链接读：链接本身放不了用户属性，Dolphin 也是读写目标。
fn read_tags_value(path: &Path) -> Result<TagsValue, TagAccessError> {
    match xattr::get_deref(path, TAGS_ATTRIBUTE) {
        Ok(Some(bytes)) => Ok(TagsValue::parse(&bytes)),
        Ok(None) => Ok(TagsValue::default()),
        Err(error) => Err(TagAccessError::from_io(&error)),
    }
}

pub fn read_tags(path: &Path) -> Result<Vec<TagName>, TagAccessError> {
    read_tags_value(path).map(|value| value.tags)
}

/// 给一批文件加上、去掉的标签。名字比较不分大小写。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagChange {
    pub add: Vec<TagName>,
    pub remove: Vec<TagName>,
}

/// `changed` 带着写进去的完整标签（不受监视的位置，比如搜索结果，按它更新）；本来就是这样的
/// 文件不写，也不出现在这里。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagChangeReport {
    pub changed: Vec<(PathBuf, Vec<TagName>)>,
    pub failed: Vec<(PathBuf, TagAccessError)>,
}

/// 逐个文件读、改、写。阻塞，调用方放到阻塞线程里。没变化的不写：写属性会改 ctime，
/// 搜索服务会因此再看一遍这个文件。
pub fn change_tags(paths: &[PathBuf], change: &TagChange) -> TagChangeReport {
    let mut report = TagChangeReport::default();
    for path in paths {
        match change_file_tags(path, change) {
            Ok(Some(tags)) => report.changed.push((path.clone(), tags)),
            Ok(None) => {}
            Err(error) => report.failed.push((path.clone(), error)),
        }
    }
    report
}

fn change_file_tags(
    path: &Path,
    change: &TagChange,
) -> Result<Option<Vec<TagName>>, TagAccessError> {
    let mut value = read_tags_value(path)?;
    let before = value.format();
    value.apply(change);
    let after = value.format();
    if after == before {
        return Ok(None);
    }
    let written = match &after {
        Some(bytes) => xattr::set_deref(path, TAGS_ATTRIBUTE, bytes),
        None => match xattr::remove_deref(path, TAGS_ATTRIBUTE) {
            Err(error) if error.raw_os_error() == Some(libc::ENODATA) => Ok(()),
            outcome => outcome,
        },
    };
    written.map_err(|error| TagAccessError::from_io(&error))?;
    Ok(Some(value.tags))
}

#[cfg(test)]
#[path = "tags_tests.rs"]
mod tests;
