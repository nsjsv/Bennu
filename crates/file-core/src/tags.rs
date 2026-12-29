//! 文件标签：名字存在文件自己的扩展属性 `user.xdg.tags` 里，逗号分隔。这是 freedesktop 通用扩展
//! 属性的约定，别的程序按它写的标签这里也认；改名、移动、复制时属性跟着文件走。
//! 标签是「名字 + 颜色」：红「工作」和蓝「工作」是两个标签。那个约定没有颜色，颜色按文件另存在
//! `user.bennu.tag_colors`，别的程序看到的名字不变。一个文件上同一个名字只有一种颜色。
//! 名字里的 `/` 是层级：「工作/发票」在「工作」下面。存的还是完整名字，按 `/` 分层的程序读得懂，
//! 不懂的看到的也只是一个名字。
//! 界面、搜索索引里的标签都是从这里读出来的副本，改标签只写文件。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::extended_attributes::{read_attribute, write_attribute, AttributeAccessError};

pub const TAGS_ATTRIBUTE: &str = "user.xdg.tags";

/// 一行一个「名字\t颜色」，灰色不写；名字里没有控制字符，制表符和换行分得开。
pub const TAG_COLORS_ATTRIBUTE: &str = "user.bennu.tag_colors";

/// 一个标签名最多这么多字节：ext4 一个文件所有扩展属性合起来只有一个块（通常 4 KiB）。
const MAX_TAG_NAME_BYTES: usize = 255;

/// 合法的标签名：每一层去掉首尾空白、空层去掉（「 工作 / 发票/」就是「工作/发票」），非空、不含逗号
/// （分隔符）和控制字符。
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
        let name = input
            .split(TAG_LEVEL_SEPARATOR)
            .map(str::trim)
            .filter(|level| !level.is_empty())
            .collect::<Vec<_>>()
            .join(TAG_LEVEL_SEPARATOR);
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
        Ok(Self(name.into_boxed_str()))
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

const TAG_LEVEL_SEPARATOR: &str = "/";

/// 一个名字从最上层起的每一层：到这一层为止的完整名字（这一支），和这一层自己的名字。「a/b」是
/// `("a", "a")`、`("a/b", "b")`。名字是规范化过的，没有空层。
pub fn tag_levels(name: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut start = 0;
    name.split(TAG_LEVEL_SEPARATOR).map(move |level| {
        let end = start + level.len();
        start = end + TAG_LEVEL_SEPARATOR.len();
        (&name[..end], level)
    })
}

/// 名字在这一支里：就是它，或在它下面的某一层。按整层比，「工作室」不在「工作」里。
pub fn tag_in_scope(name: &str, scope: &str) -> bool {
    name.strip_prefix(scope)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(TAG_LEVEL_SEPARATOR))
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
            Some((
                TagName::parse(name).ok()?.key(),
                TagColor::parse(color.trim())?,
            ))
        })
        .collect()
}

fn read_file_tags(path: &Path) -> Result<FileTags, AttributeAccessError> {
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

pub fn read_tags(path: &Path) -> Result<Vec<Tag>, AttributeAccessError> {
    read_file_tags(path).map(|file| file.tags)
}

/// 一支标签：这个名字和它下面的各层。写了颜色就只算这个颜色的（下层也要是这个颜色），没写哪种颜色都算。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagBranch {
    pub name: TagName,
    pub color: Option<TagColor>,
}

impl TagBranch {
    pub fn holds(&self, tag: &Tag) -> bool {
        self.color.is_none_or(|color| tag.color == color)
            && tag_in_scope(&tag.name.key(), &self.name.key())
    }
}

impl TagName {
    /// 最下面那一层自己的名字：「工作/发票」的「发票」。
    pub fn label(&self) -> &str {
        let (_, label) = tag_levels(&self.0).last().expect("名字至少有一层");
        label
    }

    /// 上面那一层：「工作/发票」的「工作」；最上层没有。
    pub fn above(&self) -> Option<Self> {
        let (above, _) = self.0.rsplit_once(TAG_LEVEL_SEPARATOR)?;
        Some(Self(above.into()))
    }

    /// 在 `self` 下面的 `name`。
    pub fn below(&self, name: &str) -> Result<Self, TagNameError> {
        Self::parse(&format!("{}{TAG_LEVEL_SEPARATOR}{name}", self.0))
    }

    /// 这个名字从最上层起有 `above` 那几层，把它们换成 `to`：「工作/发票」的「工作」换成「公司」是「公司/发票」。
    pub fn moved_under(&self, above: &TagName, to: &TagName) -> Result<Self, TagNameError> {
        let replaced = above.0.split(TAG_LEVEL_SEPARATOR).count();
        let kept = self.0.split(TAG_LEVEL_SEPARATOR).skip(replaced);
        let levels: Vec<&str> = std::iter::once(&*to.0).chain(kept).collect();
        Self::parse(&levels.join(TAG_LEVEL_SEPARATOR))
    }
}

/// 改标签的一步。一串按顺序作用在每个文件上（`apply_tag_edits`）：界面上的预览和写文件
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

/// 对一批文件的标签做什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagChange {
    Edits(Vec<TagEdit>),
    /// 整支改名，下层跟着走。
    Rename {
        branch: TagBranch,
        to: TagName,
    },
    /// 整支去掉。
    Remove(TagBranch),
}

impl TagChange {
    fn apply(&self, tags: &mut Vec<Tag>) -> Result<(), TagNameError> {
        match self {
            Self::Edits(edits) => apply_tag_edits(tags, edits),
            Self::Remove(branch) => tags.retain(|tag| !branch.holds(tag)),
            Self::Rename { branch, to } => *tags = renamed_tags(tags, branch, to)?,
        }
        Ok(())
    }
}

/// `branch` 这一支改叫 `to`，别的不动。改完名字撞上的合成一个：颜色用改名的那个，位置用在前的那个。
pub fn renamed_tags(
    tags: &[Tag],
    branch: &TagBranch,
    to: &TagName,
) -> Result<Vec<Tag>, TagNameError> {
    let mut renamed: Vec<Tag> = Vec::with_capacity(tags.len());
    for tag in tags {
        let moved = branch.holds(tag);
        let name = match moved {
            true => tag.name.moved_under(&branch.name, to)?,
            false => tag.name.clone(),
        };
        let key = name.key();
        match renamed.iter_mut().find(|known| known.name.key() == key) {
            Some(known) if moved => known.color = tag.color,
            Some(_) => {}
            None => renamed.push(Tag {
                name,
                color: tag.color,
            }),
        }
    }
    Ok(renamed)
}

/// 一个文件上的标签从什么换成了什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTagChange {
    pub path: PathBuf,
    pub before: Vec<Tag>,
    pub after: Vec<Tag>,
}

impl FileTagChange {
    pub fn reversed(self) -> Self {
        Self {
            path: self.path,
            before: self.after,
            after: self.before,
        }
    }
}

/// 读、改、写一个文件的标签，阻塞。本来就是这样的不写，返回 `None`：写属性会改 ctime，搜索服务会因此再看一遍
/// 这个文件。
pub fn change_file_tags(
    path: &Path,
    change: &TagChange,
) -> Result<Option<FileTagChange>, AttributeAccessError> {
    rewrite_file_tags(path, |tags| {
        let mut changed = tags.to_vec();
        change
            .apply(&mut changed)
            .map_err(|error| AttributeAccessError::Other(error.to_string()))?;
        Ok(changed)
    })
}

/// 把记着的一次改动再做一遍（撤销时给的是反过来的），阻塞。文件上的标签之后又在别处改过时，只加上、去掉那一次的，
/// 别的留着。
pub fn replay_file_tags(
    change: &FileTagChange,
) -> Result<Option<FileTagChange>, AttributeAccessError> {
    let FileTagChange {
        path,
        before,
        after,
    } = change;
    rewrite_file_tags(path, |tags| {
        if tags == before {
            return Ok(after.clone());
        }
        let gone = before.iter().filter(|tag| !after.contains(tag));
        let come = after.iter().filter(|tag| !before.contains(tag));
        let edits: Vec<TagEdit> = gone
            .cloned()
            .map(TagEdit::Remove)
            .chain(come.cloned().map(TagEdit::Add))
            .collect();
        let mut changed = tags.to_vec();
        apply_tag_edits(&mut changed, &edits);
        Ok(changed)
    })
}

fn rewrite_file_tags(
    path: &Path,
    rewrite: impl FnOnce(&[Tag]) -> Result<Vec<Tag>, AttributeAccessError>,
) -> Result<Option<FileTagChange>, AttributeAccessError> {
    let FileTags {
        tags: before,
        foreign,
    } = read_file_tags(path)?;
    let after = rewrite(&before)?;
    if after == before {
        return Ok(None);
    }
    // 先名字后颜色：颜色写不进去，名字已在，标签只是暂时灰色。
    let names_after = names_value(&after, &foreign);
    if names_after != names_value(&before, &foreign) {
        write_attribute(path, TAGS_ATTRIBUTE, names_after.as_deref())?;
    }
    // 和存着的原文比：别的程序去掉了名字，颜色还留在那里，不清掉的话同名的加回来又是那个颜色。
    let colors_after = colors_value(&after);
    if colors_after != read_attribute(path, TAG_COLORS_ATTRIBUTE)? {
        write_attribute(path, TAG_COLORS_ATTRIBUTE, colors_after.as_deref())?;
    }
    Ok(Some(FileTagChange {
        path: path.to_path_buf(),
        before,
        after,
    }))
}

#[cfg(test)]
#[path = "tags_tests.rs"]
mod tests;
