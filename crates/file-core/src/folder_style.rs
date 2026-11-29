//! 文件夹样式：图标的颜色、叠在上面的小图标、封面图。存在文件夹自己的扩展属性里，改名、移动跟着走，
//! 不多出文件。封面只记图片路径（文件管理器的通行做法：图片改了封面跟着变，图片没了回到默认图标）；
//! ext4 一个文件的扩展属性一共只有约 4 KiB，存图片本身只能存很小的。

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::extended_attributes::{read_attribute, write_attribute, AttributeAccessError};
use crate::tags::TagColor;

/// `键\0值\0` 一对对：路径里不会有 NUL，有换行也分得开。
pub const FOLDER_STYLE_ATTRIBUTE: &str = "user.bennu.folder_style";

const COLOR_KEY: &[u8] = b"color";
const EMBLEM_KEY: &[u8] = b"emblem";
const COVER_KEY: &[u8] = b"cover";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderStyle {
    /// 文件夹图标的颜色（和标签同一套色块）。
    pub color: Option<TagColor>,
    pub emblem: Option<FolderEmblem>,
    /// 封面图的绝对路径。
    pub cover: Option<PathBuf>,
}

/// 还在的封面图：路径和看到时的大小、修改时间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderCover {
    pub path: PathBuf,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl FolderCover {
    /// 阻塞：一次 `stat`。不是普通文件（删了、移走了、换成了目录）就没有：显示默认图标。
    pub(crate) fn look_at(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
        Some(Self {
            path: path.to_path_buf(),
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

/// 叠在文件夹图标右下的小图标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FolderEmblem {
    Music,
    Videos,
    Pictures,
    Documents,
    Code,
    Downloads,
    Favorite,
    Terminal,
    Home,
    Private,
    Bookmark,
    Tag,
}

impl FolderEmblem {
    pub const ALL: [Self; 12] = [
        Self::Music,
        Self::Videos,
        Self::Pictures,
        Self::Documents,
        Self::Code,
        Self::Downloads,
        Self::Favorite,
        Self::Terminal,
        Self::Home,
        Self::Private,
        Self::Bookmark,
        Self::Tag,
    ];

    /// 存进属性的写法。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Music => "music",
            Self::Videos => "videos",
            Self::Pictures => "pictures",
            Self::Documents => "documents",
            Self::Code => "code",
            Self::Downloads => "downloads",
            Self::Favorite => "favorite",
            Self::Terminal => "terminal",
            Self::Home => "home",
            Self::Private => "private",
            Self::Bookmark => "bookmark",
            Self::Tag => "tag",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|emblem| emblem.as_str() == text)
    }
}

impl FolderStyle {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// 都没设就是 `None`：删掉属性，不留空值。
    fn encode(&self) -> Option<Vec<u8>> {
        let mut value = Vec::new();
        let mut pair = |key: &[u8], text: &[u8]| {
            value.extend_from_slice(key);
            value.push(0);
            value.extend_from_slice(text);
            value.push(0);
        };
        if let Some(color) = self.color {
            pair(COLOR_KEY, color.as_str().as_bytes());
        }
        if let Some(emblem) = self.emblem {
            pair(EMBLEM_KEY, emblem.as_str().as_bytes());
        }
        if let Some(cover) = &self.cover {
            pair(COVER_KEY, cover.as_os_str().as_bytes());
        }
        (!value.is_empty()).then_some(value)
    }

    /// 认不得的键、写坏的值、相对路径都当没设：别人手改坏了只是回到默认样子。
    fn decode(bytes: &[u8]) -> Self {
        let mut style = Self::default();
        let mut fields = bytes.split(|byte| *byte == 0);
        while let (Some(key), Some(value)) = (fields.next(), fields.next()) {
            let text = std::str::from_utf8(value).ok();
            match key {
                COLOR_KEY => style.color = text.and_then(TagColor::parse),
                EMBLEM_KEY => style.emblem = text.and_then(FolderEmblem::parse),
                COVER_KEY => {
                    let cover = Path::new(OsStr::from_bytes(value));
                    style.cover = cover.is_absolute().then(|| cover.to_path_buf());
                }
                _ => {}
            }
        }
        style
    }
}

pub fn read_folder_style(folder: &Path) -> Result<FolderStyle, AttributeAccessError> {
    Ok(read_attribute(folder, FOLDER_STYLE_ATTRIBUTE)?
        .map(|bytes| FolderStyle::decode(&bytes))
        .unwrap_or_default())
}

/// 改样式的一项；别的项保持每个文件夹原来的（给几个文件夹一起换颜色，各自的封面不动）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderStyleEdit {
    Color(Option<TagColor>),
    Emblem(Option<FolderEmblem>),
    Cover(Option<PathBuf>),
    /// 全部回到默认。
    Clear,
}

impl FolderStyleEdit {
    fn apply(&self, style: &mut FolderStyle) {
        match self {
            Self::Color(color) => style.color = *color,
            Self::Emblem(emblem) => style.emblem = *emblem,
            Self::Cover(cover) => style.cover = cover.clone(),
            Self::Clear => *style = FolderStyle::default(),
        }
    }
}

/// `changed` 带着写进去的完整样式；本来就是这样的文件夹不写，也不出现在这里。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderStyleChangeReport {
    pub changed: Vec<(PathBuf, FolderStyle)>,
    pub failed: Vec<(PathBuf, AttributeAccessError)>,
}

/// 逐个文件夹读、改、写。阻塞，调用方放到阻塞线程里。没变化的不写（写属性会改 ctime）。
pub fn change_folder_styles(folders: &[PathBuf], edit: &FolderStyleEdit) -> FolderStyleChangeReport {
    let mut report = FolderStyleChangeReport::default();
    for folder in folders {
        let changed = read_folder_style(folder).and_then(|before| {
            let mut after = before.clone();
            edit.apply(&mut after);
            if after == before {
                return Ok(None);
            }
            write_attribute(folder, FOLDER_STYLE_ATTRIBUTE, after.encode().as_deref())?;
            Ok(Some(after))
        });
        match changed {
            Ok(Some(style)) => report.changed.push((folder.clone(), style)),
            Ok(None) => {}
            Err(error) => report.failed.push((folder.clone(), error)),
        }
    }
    report
}

#[cfg(test)]
#[path = "folder_style_tests.rs"]
mod tests;
