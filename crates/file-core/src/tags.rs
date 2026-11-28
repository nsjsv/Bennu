//! 文件标签：名字存在文件自己的扩展属性 `user.xdg.tags` 里，逗号分隔。这是 freedesktop 通用扩展
//! 属性的约定，别的程序按它写的标签这里也认；改名、移动、复制时属性跟着文件走。
//! 标签是「名字 + 颜色」：红「工作」和蓝「工作」是两个标签。那个约定没有颜色，颜色按文件另存在
//! `user.bennu.tag_colors`，别的程序看到的名字不变。一个文件上同一个名字只有一种颜色。
//! 界面、搜索索引里的标签都是从这里读出来的副本，改标签只写文件。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const TAGS_ATTRIBUTE: &str = "user.xdg.tags";

/// 一行一个「名字\t颜色」，灰色不写；名字里没有控制字符，制表符和换行分得开。
pub const TAG_COLORS_ATTRIBUTE: &str = "user.bennu.tag_colors";

/// 一个标签名最多这么多字节：ext4 一个文件所有扩展属性合起来只有一个块（通常 4 KiB）。
const MAX_TAG_NAME_BYTES: usize = 255;

/// 合法的标签名：去掉首尾空白、非空、不含逗号（分隔符）和控制字符。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TagName(Box<str>);

impl TryFrom<String> for TagName {
    type Error = TagNameError;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        Self::parse(&name)
    }
}

impl From<TagName> for String {
    fn from(name: TagName) -> Self {
        name.0.into()
    }
}

impl std::fmt::Display for TagNameError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Empty => "empty tag name",
            Self::ContainsComma => "tag name contains a comma",
            Self::ContainsControl => "tag name contains a control character",
            Self::TooLong => "tag name is too long",
        })
    }
}

/// 标签的颜色。没记颜色的（别的程序写的）是灰色。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum TagColor {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    #[default]
    Gray,
}

impl TagColor {
    pub const ALL: [Self; 7] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
        Self::Gray,
    ];

    /// 存进文件和索引的写法。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Gray => "gray",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.as_str() == text)
    }
}

/// 一个标签：名字不分大小写、颜色相同的是同一个（`identity`）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Tag {
    pub name: TagName,
    pub color: TagColor,
}

impl Tag {
    pub fn identity(&self) -> (String, TagColor) {
        (self.name.key(), self.color)
    }
}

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
}

/// 一个文件上的标签，和名字属性里认不得、写回时必须原样带上的项。
#[derive(Debug, Default, PartialEq, Eq)]
struct FileTags {
    tags: Vec<Tag>,
    foreign: Vec<Vec<u8>>,
}

/// 空了返回 None：属性该删掉，而不是留一个空串。
fn names_value(tags: &[Tag], foreign: &[Vec<u8>]) -> Option<Vec<u8>> {
    let items = tags
        .iter()
        .map(|tag| tag.name.as_str().as_bytes())
        .chain(foreign.iter().map(Vec::as_slice))
        .collect::<Vec<_>>();
    (!items.is_empty()).then(|| items.join(&b","[..]))
}

fn colors_value(tags: &[Tag]) -> Option<Vec<u8>> {
    let lines = tags
        .iter()
        .filter(|tag| tag.color != TagColor::Gray)
        .map(|tag| format!("{}\t{}", tag.name.as_str(), tag.color.as_str()))
        .collect::<Vec<_>>();
    (!lines.is_empty()).then(|| lines.join("\n").into_bytes())
}

/// 颜色属性里写错的行、名字已经不在的行都不认：别的程序改了名字，多出来的颜色没人用。
fn parse_colors(bytes: &[u8]) -> HashMap<String, TagColor> {
    bytes
        .split(|byte| *byte == b'\n')
        .filter_map(|line| {
            let (name, color) = std::str::from_utf8(line).ok()?.split_once('\t')?;
            Some((tag_key(name.trim()), TagColor::parse(color.trim())?))
        })
        .collect()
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

/// 跟着符号链接读：链接本身放不了用户属性，标签属于它指向的文件。
fn read_attribute(path: &Path, attribute: &str) -> Result<Option<Vec<u8>>, TagAccessError> {
    xattr::get_deref(path, attribute).map_err(|error| TagAccessError::from_io(&error))
}

fn read_file_tags(path: &Path) -> Result<FileTags, TagAccessError> {
    let names = read_attribute(path, TAGS_ATTRIBUTE)?
        .map(|bytes| TagsValue::parse(&bytes))
        .unwrap_or_default();
    let colors = if names.tags.is_empty() {
        HashMap::new()
    } else {
        read_attribute(path, TAG_COLORS_ATTRIBUTE)?
            .map(|bytes| parse_colors(&bytes))
            .unwrap_or_default()
    };
    let tags = names
        .tags
        .into_iter()
        .map(|name| Tag {
            color: colors.get(&name.key()).copied().unwrap_or_default(),
            name,
        })
        .collect();
    Ok(FileTags {
        tags,
        foreign: names.foreign,
    })
}

pub fn read_tags(path: &Path) -> Result<Vec<Tag>, TagAccessError> {
    read_file_tags(path).map(|file| file.tags)
}

/// 改标签的一步。一串按顺序作用在每个文件上（`apply_tag_edits`）：编辑对话框的预览和写文件
/// 走同一份规则，看到的就是写进去的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagEdit {
    /// 每个文件都加上；已有同名的换成这个颜色：一个文件上一个名字只有一种颜色。
    Add(Tag),
    /// 名字（不分大小写）和颜色都对上的才去掉。
    Remove(Tag),
    /// 带着这个标签的换成另一种颜色，没带的不加：只在一部分文件上的标签换颜色，别的文件不该多出它。
    Recolor(Tag, TagColor),
}

pub fn apply_tag_edits(tags: &mut Vec<Tag>, edits: &[TagEdit]) {
    for edit in edits {
        match edit {
            TagEdit::Add(added) => {
                let key = added.name.key();
                match tags.iter_mut().find(|tag| tag.name.key() == key) {
                    Some(tag) => tag.color = added.color,
                    None => tags.push(added.clone()),
                }
            }
            TagEdit::Remove(gone) => tags.retain(|tag| tag.identity() != gone.identity()),
            TagEdit::Recolor(from, to) => {
                if let Some(tag) = tags
                    .iter_mut()
                    .find(|tag| tag.identity() == from.identity())
                {
                    tag.color = *to;
                }
            }
        }
    }
}

/// `changed` 带着写进去的完整标签（不受监视的位置，比如搜索结果，按它更新）；本来就是这样的
/// 文件不写，也不出现在这里。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagChangeReport {
    pub changed: Vec<(PathBuf, Vec<Tag>)>,
    pub failed: Vec<(PathBuf, TagAccessError)>,
}

/// 逐个文件读、改、写。阻塞，调用方放到阻塞线程里。没变化的不写：写属性会改 ctime，
/// 搜索服务会因此再看一遍这个文件。
pub fn change_tags(paths: &[PathBuf], edits: &[TagEdit]) -> TagChangeReport {
    let mut report = TagChangeReport::default();
    for path in paths {
        match change_file_tags(path, edits) {
            Ok(Some(tags)) => report.changed.push((path.clone(), tags)),
            Ok(None) => {}
            Err(error) => report.failed.push((path.clone(), error)),
        }
    }
    report
}

fn change_file_tags(path: &Path, edits: &[TagEdit]) -> Result<Option<Vec<Tag>>, TagAccessError> {
    let FileTags { tags, foreign } = read_file_tags(path)?;
    let mut changed = tags.clone();
    apply_tag_edits(&mut changed, edits);
    if changed == tags {
        return Ok(None);
    }
    // 先名字后颜色：颜色写不进去，名字已在，标签只是暂时灰色。
    let names_after = names_value(&changed, &foreign);
    if names_after != names_value(&tags, &foreign) {
        write_attribute(path, TAGS_ATTRIBUTE, names_after.as_deref())?;
    }
    let colors_after = colors_value(&changed);
    if colors_after != colors_value(&tags) {
        write_attribute(path, TAG_COLORS_ATTRIBUTE, colors_after.as_deref())?;
    }
    Ok(Some(changed))
}

/// 空了就删掉属性，而不是留一个空串。
fn write_attribute(
    path: &Path,
    attribute: &str,
    value: Option<&[u8]>,
) -> Result<(), TagAccessError> {
    let written = match value {
        Some(bytes) => xattr::set_deref(path, attribute, bytes),
        None => match xattr::remove_deref(path, attribute) {
            Err(error) if error.raw_os_error() == Some(libc::ENODATA) => Ok(()),
            outcome => outcome,
        },
    };
    written.map_err(|error| TagAccessError::from_io(&error))
}

#[cfg(test)]
#[path = "tags_tests.rs"]
mod tests;
