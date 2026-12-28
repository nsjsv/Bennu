//! 文件夹样式：图标的颜色、叠在上面的小图标，或者整个换成别的图标。存在文件夹自己的扩展属性里，改名、
//! 移动跟着走，不多出文件。换成图片的只记路径（文件管理器的通行做法：图片改了跟着变，图片没了回到默认
//! 图标）；ext4 一个文件的扩展属性一共只有约 4 KiB，存图片本身只能存很小的。

use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::extended_attributes::{read_attribute, write_attribute, AttributeAccessError};
use crate::tags::TagColor;

/// `键\0值\0` 一对对：路径里不会有 NUL，有换行也分得开。
pub const FOLDER_STYLE_ATTRIBUTE: &str = "user.bennu.folder_style";

const COLOR_KEY: &[u8] = b"color";
const EMBLEM_KEY: &[u8] = b"emblem";
const THEMED_ICON_KEY: &[u8] = b"icon";
const COVER_KEY: &[u8] = b"cover";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderStyle {
    /// 文件夹图标的颜色（和标签同一套色块）。
    pub color: Option<TagColor>,
    pub emblem: Option<FolderEmblem>,
    /// 整个换成它；画得出它时颜色、小图标不起作用。
    pub icon: Option<FolderIcon>,
}

/// 代替文件夹图标的那一个。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FolderIcon {
    /// 图标主题、装了的程序带的，只记名字：换了主题跟着变，换台电脑也认。
    Themed(Arc<str>),
    /// 图片文件的绝对路径。
    Picture(PathBuf),
}

/// 还在的封面图：路径和看到时的大小、修改时间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderCover {
    pub path: PathBuf,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

impl FolderCover {
    /// 阻塞。样式里选的图片在就用它，不在再看文件夹自己的 `.directory` 指的图：从别的文件管理器
    /// 搬过来的文件夹不用重设，在这里另设的盖过它。
    pub(crate) fn find(folder: &Path, style: &FolderStyle) -> Option<Self> {
        let chosen = match &style.icon {
            Some(FolderIcon::Themed(_)) => return None,
            Some(FolderIcon::Picture(picture)) => Self::look_at(picture),
            None => None,
        };
        chosen.or_else(|| {
            directory_file_icon(folder)
                .as_deref()
                .and_then(Self::look_at)
        })
    }

    /// 阻塞：一次 `stat`。不是普通文件（删了、移走了、换成了目录）就没有：显示默认图标。
    fn look_at(path: &Path) -> Option<Self> {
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
        match &self.icon {
            Some(FolderIcon::Themed(name)) => pair(THEMED_ICON_KEY, name.as_bytes()),
            Some(FolderIcon::Picture(picture)) => pair(COVER_KEY, picture.as_os_str().as_bytes()),
            None => {}
        }
        (!value.is_empty()).then_some(value)
    }

    /// 认不得的键、写坏的值、相对路径、带 `/` 的图标名都当没设：别人手改坏了只是回到默认样子，压缩包、
    /// U 盘带来的名字也指不到主题外面去。
    fn decode(bytes: &[u8]) -> Self {
        let mut style = Self::default();
        let mut fields = bytes.split(|byte| *byte == 0);
        while let (Some(key), Some(value)) = (fields.next(), fields.next()) {
            let text = std::str::from_utf8(value).ok();
            match key {
                COLOR_KEY => style.color = text.and_then(TagColor::parse),
                EMBLEM_KEY => style.emblem = text.and_then(FolderEmblem::parse),
                THEMED_ICON_KEY => {
                    let name = text.filter(|name| !name.is_empty() && !name.contains('/'));
                    style.icon = name.map(|name| FolderIcon::Themed(name.into()));
                }
                COVER_KEY => {
                    let picture = Path::new(OsStr::from_bytes(value));
                    style.icon = picture
                        .is_absolute()
                        .then(|| FolderIcon::Picture(picture.to_path_buf()));
                }
                _ => {}
            }
        }
        style
    }
}

/// 别人手写的、文件管理器写的都只有几行；多出来的不读，免得一个大文件拖慢一屏。
const DIRECTORY_FILE_READ_LIMIT: u64 = 64 * 1024;

/// 文件夹里 `.directory`（Desktop Entry 格式）`[Desktop Entry]` 组 `Icon=` 指的图片：绝对路径照用，
/// `./` 开头的相对这个文件夹。别的写法（裸名字、`../` 开头）是图标主题里的名字，文件夹图标是自带的
/// 一套，不认。值不反转义：图片路径里难得有反斜杠，有就是找不到图、回到默认图标。阻塞：一次 `open`，
/// 绝大多数文件夹没有这个文件。
fn directory_file_icon(folder: &Path) -> Option<PathBuf> {
    // 不阻塞地打开、只读普通文件：别人的文件夹里 `.directory` 可以是管道，照常打开会一直等有人写，
    // 这一屏剩下的条目都读不到；也可以指向终端，不能让它成了本进程的控制终端。
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(folder.join(".directory"))
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = Vec::new();
    file.take(DIRECTORY_FILE_READ_LIMIT)
        .read_to_end(&mut text)
        .ok()?;
    let icon = desktop_entry_icon(&text)?;
    if icon.starts_with(b"/") {
        Some(PathBuf::from(OsStr::from_bytes(icon)))
    } else {
        icon.strip_prefix(b"./")
            .map(|relative| folder.join(OsStr::from_bytes(relative)))
    }
}

fn desktop_entry_icon(text: &[u8]) -> Option<&[u8]> {
    let mut in_desktop_entry = false;
    for line in text.split(|byte| *byte == b'\n') {
        let line = line.trim_ascii();
        if line.starts_with(b"[") {
            in_desktop_entry = line == b"[Desktop Entry]";
            continue;
        }
        let Some(equals) = line.iter().position(|byte| *byte == b'=') else {
            continue;
        };
        if in_desktop_entry && line[..equals].trim_ascii() == b"Icon" {
            return Some(line[equals + 1..].trim_ascii());
        }
    }
    None
}

pub fn read_folder_style(folder: &Path) -> Result<FolderStyle, AttributeAccessError> {
    Ok(read_attribute(folder, FOLDER_STYLE_ATTRIBUTE)?
        .map(|bytes| FolderStyle::decode(&bytes))
        .unwrap_or_default())
}

/// 改样式的一项；别的项保持每个文件夹原来的（给几个文件夹一起换颜色，各自的图标不动）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderStyleEdit {
    Color(Option<TagColor>),
    Emblem(Option<FolderEmblem>),
    Icon(Option<FolderIcon>),
    /// 全部回到默认。
    Clear,
}

impl FolderStyleEdit {
    fn apply(&self, style: &mut FolderStyle) {
        match self {
            Self::Color(color) => style.color = *color,
            Self::Emblem(emblem) => style.emblem = *emblem,
            Self::Icon(icon) => style.icon = icon.clone(),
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
