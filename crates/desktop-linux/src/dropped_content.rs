//! 从别的程序拖进来、不是现成文件的东西（浏览器里的图片、选中的文字、网址）：怎么读、读到
//! 的算什么。存成什么名字、写到哪儿是界面的事。
//!
//! 一次拖放可能同时给好几种格式，读哪种要看读到的内容：网址列表里是本机文件就按文件复制、
//! 移动（截图工具、看图程序也给图片数据，但该拷原文件）；是网址时浏览器多半同时给了图片
//! 数据，图片优先，读不出来再存网址。网址从不去访问：只写一个链接文件。

use std::path::PathBuf;

use crate::file_clipboard::{
    parse_file_uri_list, parse_gnome_copied_files, FileClipboardOperation, FileClipboardSelection,
    GNOME_COPIED_FILES_MIME, URI_LIST_MIME,
};
use crate::FileAccess;

/// 拖进来的一种格式最多读这么大，再大的整次拖放不收（不能为一次拖放把内存撑爆）。两种传输都
/// 边读边按它截断，交给 [`DropReading::accept`] 的数据不会更大。
pub(crate) const MAX_DROPPED_CONTENT_BYTES: usize = 64 * 1024 * 1024;

/// 程序把一个文件的内容直接给出来的格式（浏览器拖图片时给原图），后面可以跟 `;name="…"`。
const FILE_CONTENTS_MIME: &str = "application/octet-stream";
const IMAGE_MIMES: [&str; 7] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/avif",
    "image/bmp",
    "image/tiff",
];
const TEXT_MIMES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

/// 拖放目标收哪些东西。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DropAcceptance {
    /// 文件，和不是文件的内容（图片、文字、网址：界面存成新文件）。文件管理器窗口。
    FilesAndContent,
    /// 只收现成的文件（文件选择窗：要的是已有的文件，存不了新内容）。
    FilesOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DroppedPayload {
    Files(FileClipboardSelection),
    Content(DroppedContent),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DroppedContent {
    /// 图片数据，扩展名按实际格式。
    Image {
        bytes: Vec<u8>,
        extension: &'static str,
    },
    /// 程序给的一个文件的内容和它起的名字；是认得出的图片，扩展名按实际格式改过。
    NamedFile {
        name: String,
        bytes: Vec<u8>,
    },
    Text(String),
    /// 网址（http、https，不带账号密码）：存成链接文件，不访问。
    WebLinks(Vec<String>),
}

/// 一次拖放的读法：先读哪种格式，读到之后够不够，要不要再读一种。
#[derive(Debug, Clone)]
pub(crate) struct DropReading {
    offered: Vec<String>,
    /// 网址列表里读到的网址：后面的图片读不出来时存它们。
    links: Option<Vec<String>>,
    read: Vec<String>,
    acceptance: DropAcceptance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DropStep {
    Read(String),
    Finished(Result<DroppedPayload, String>),
}

impl DropReading {
    /// 收得下这次拖放的格式里先读的那个；一个都收不下时是 `None`。`internal_mime` 只在本进程
    /// 正拖着东西时给（别的进程——另一个窗口——给的内部格式读不出拖动会话，按普通文件列表收）。
    pub(crate) fn start(
        offered: &[String],
        internal_mime: &str,
        acceptance: DropAcceptance,
    ) -> Option<(Self, String)> {
        let reading = Self {
            offered: offered.to_vec(),
            links: None,
            read: Vec::new(),
            acceptance,
        };
        let first = [internal_mime, GNOME_COPIED_FILES_MIME, URI_LIST_MIME]
            .into_iter()
            .find_map(|mime| reading.offered_mime(mime))
            .or_else(|| reading.next_content_mime())?;
        Some((reading, first))
    }

    /// 读完 `mime` 的 `data`：成了，或者还要再读哪种。
    pub(crate) fn accept(&mut self, mime: &str, data: &[u8], internal_mime: &str) -> DropStep {
        self.read.push(mime.to_owned());
        if mime == internal_mime || mime == GNOME_COPIED_FILES_MIME {
            return DropStep::Finished(files_payload(mime, data, internal_mime));
        }
        if mime == URI_LIST_MIME {
            let text = String::from_utf8_lossy(data);
            return match uri_list(&text) {
                UriList::Files(paths) => {
                    DropStep::Finished(Ok(DroppedPayload::Files(FileClipboardSelection::new(
                        FileClipboardOperation::Copy,
                        paths,
                        FileAccess::Own,
                    ))))
                }
                UriList::Links(links) => {
                    self.links = Some(links);
                    self.fall_back(String::new())
                }
                UriList::Refused(reason) => self.fall_back(reason),
            };
        }
        if is_image_mime(mime) {
            return match image_extension(data) {
                Some(extension) => {
                    DropStep::Finished(Ok(DroppedPayload::Content(DroppedContent::Image {
                        bytes: data.to_vec(),
                        extension,
                    })))
                }
                None => self.fall_back(format!("the dropped {mime} is not a known image format")),
            };
        }
        if let Some(name) = file_contents_name(mime) {
            return match image_extension(data) {
                Some(extension) => {
                    DropStep::Finished(Ok(DroppedPayload::Content(DroppedContent::NamedFile {
                        name: with_extension(&name, extension),
                        bytes: data.to_vec(),
                    })))
                }
                None => self.fall_back(format!("the dropped {mime} is not a known image format")),
            };
        }
        if TEXT_MIMES.contains(&mime) {
            let text = String::from_utf8_lossy(data).into_owned();
            return DropStep::Finished(text_payload(text));
        }
        DropStep::Finished(Err(format!("{mime} cannot be dropped here")))
    }

    /// 这种读不成：读下一种内容格式；都试过了就存网址列表里的网址，再没有就报 `reason`。
    /// 只收文件时没有下一种。
    fn fall_back(&mut self, reason: String) -> DropStep {
        if self.acceptance == DropAcceptance::FilesOnly {
            return DropStep::Finished(Err(if reason.is_empty() {
                "only files can be dropped here".to_owned()
            } else {
                reason
            }));
        }
        if let Some(mime) = self.next_content_mime() {
            return DropStep::Read(mime);
        }
        match self.links.take() {
            Some(links) => {
                DropStep::Finished(Ok(DroppedPayload::Content(DroppedContent::WebLinks(links))))
            }
            None if reason.is_empty() => {
                DropStep::Finished(Err("nothing in this drop can be saved".to_owned()))
            }
            None => DropStep::Finished(Err(reason)),
        }
    }

    /// 还没读过的内容格式里最好的：图片数据、文件内容；没有网址时再是文字（网址列表已经说了
    /// 是网址，文字多半只是同一个网址）。
    fn next_content_mime(&self) -> Option<String> {
        if self.acceptance == DropAcceptance::FilesOnly {
            return None;
        }
        let images = IMAGE_MIMES
            .into_iter()
            .filter_map(|mime| self.offered_mime(mime));
        let file_contents = self
            .offered
            .iter()
            .find(|mime| file_contents_name(mime).is_some())
            .cloned();
        let text = TEXT_MIMES
            .into_iter()
            .filter(|_| self.links.is_none())
            .filter_map(|mime| self.offered_mime(mime));
        images
            .chain(file_contents)
            .chain(text)
            .find(|mime| !self.read.contains(mime))
    }

    fn offered_mime(&self, mime: &str) -> Option<String> {
        self.offered
            .iter()
            .any(|offered| offered == mime)
            .then(|| mime.to_owned())
    }
}

fn files_payload(mime: &str, data: &[u8], internal_mime: &str) -> Result<DroppedPayload, String> {
    let text = std::str::from_utf8(data).map_err(|error| format!("{mime}: {error}"))?;
    let selection = if mime == GNOME_COPIED_FILES_MIME {
        let paths = parse_gnome_copied_files(text)
            .map_err(|error| error.to_string())?
            .paths;
        FileClipboardSelection::new(FileClipboardOperation::Copy, paths, FileAccess::Own)
    } else {
        let paths = parse_file_uri_list(text).map_err(|error| error.to_string())?;
        let operation = if mime == internal_mime {
            FileClipboardOperation::Move
        } else {
            FileClipboardOperation::Copy
        };
        FileClipboardSelection::new(operation, paths, FileAccess::Own)
    };
    Ok(DroppedPayload::Files(selection))
}

enum UriList {
    Files(Vec<PathBuf>),
    Links(Vec<String>),
    Refused(String),
}

/// 网址列表：全是本机文件，或全是网址；两样混着的不收，免得一半当文件拷、一半丢掉。
fn uri_list(text: &str) -> UriList {
    if let Ok(paths) = parse_file_uri_list(text) {
        return UriList::Files(paths);
    }
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect::<Vec<_>>();
    match lines
        .iter()
        .map(|line| web_link(line))
        .collect::<Option<Vec<_>>>()
    {
        Some(links) if !links.is_empty() => UriList::Links(links),
        _ => UriList::Refused("the dropped list mixes files with other addresses".to_owned()),
    }
}

/// 文字：一行本机文件地址按文件，一个网址按链接，别的存成文字。
fn text_payload(text: String) -> Result<DroppedPayload, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("the dropped text is empty".to_owned());
    }
    if trimmed.starts_with("file:") {
        if let Ok(paths) = parse_file_uri_list(trimmed) {
            return Ok(DroppedPayload::Files(FileClipboardSelection::new(
                FileClipboardOperation::Copy,
                paths,
                FileAccess::Own,
            )));
        }
    }
    if let Some(link) = web_link(trimmed) {
        return Ok(DroppedPayload::Content(DroppedContent::WebLinks(vec![
            link,
        ])));
    }
    Ok(DroppedPayload::Content(DroppedContent::Text(text)))
}

/// 能存成链接的网址：http、https，有主机，不带账号密码（不把密码写进文件），一行里没有空白。
pub fn web_link(text: &str) -> Option<String> {
    if text.chars().any(char::is_whitespace) {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    let usable = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none();
    usable.then(|| url.to_string())
}

/// 网址存成的链接文件（`.desktop`）：freedesktop 的 `Type=Link`，没有 `Exec`，打开它不会运行任何
/// 程序；也不加执行权限。
pub fn web_link_desktop_entry(url: &str, name: &str) -> String {
    let file = gio::glib::KeyFile::new();
    file.set_string(DESKTOP_ENTRY, "Type", "Link");
    file.set_string(DESKTOP_ENTRY, "Name", name);
    file.set_string(DESKTOP_ENTRY, "URL", url);
    file.set_string(DESKTOP_ENTRY, "Icon", "text-html");
    file.to_data().to_string()
}

/// 链接文件里的网址：`Type=Link`、没有 `Exec`、网址能存成链接（[`web_link`]）。别的 `.desktop`
/// （程序启动器等）不算，照旧打开。
pub fn web_link_of_desktop_entry(text: &str) -> Option<String> {
    let file = gio::glib::KeyFile::new();
    file.load_from_data(text, gio::glib::KeyFileFlags::NONE)
        .ok()?;
    let is_link = file.string(DESKTOP_ENTRY, "Type").ok()? == "Link"
        && !file.has_key(DESKTOP_ENTRY, "Exec").unwrap_or(true);
    is_link
        .then(|| file.string(DESKTOP_ENTRY, "URL").ok())
        .flatten()
        .and_then(|url| web_link(&url))
}

const DESKTOP_ENTRY: &str = "Desktop Entry";

fn is_image_mime(mime: &str) -> bool {
    IMAGE_MIMES.contains(&mime)
}

/// `application/octet-stream;name="a.jpg"` 里程序起的名字（没给就叫 `image`）；别的格式不是。
fn file_contents_name(mime: &str) -> Option<String> {
    let (base, parameters) = mime.split_once(';').unwrap_or((mime, ""));
    if base.trim() != FILE_CONTENTS_MIME {
        return None;
    }
    let name = parameters
        .split(';')
        .filter_map(|parameter| parameter.trim().strip_prefix("name="))
        .map(|value| value.trim_matches('"'))
        .map(|value| value.rsplit('/').next().unwrap_or(value).to_owned())
        .find(|value| !value.is_empty() && value != "." && value != "..");
    Some(name.unwrap_or_else(|| "image".to_owned()))
}

/// 按文件头认图片格式；认不出的不当图片存。
fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    let starts = |magic: &[u8]| bytes.starts_with(magic);
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if starts(b"\xff\xd8\xff") {
        Some("jpg")
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && starts(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && matches!(&bytes[8..12], b"avif" | b"avis")
    {
        Some("avif")
    } else if starts(b"BM") && bytes.len() >= 14 {
        Some("bmp")
    } else if starts(b"II*\0") || starts(b"MM\0*") {
        Some("tiff")
    } else {
        None
    }
}

/// 换成实际格式的扩展名（`photo.php` 拖出来的是 JPEG 时叫 `photo.jpg`）。
fn with_extension(name: &str, extension: &str) -> String {
    let stem = match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    };
    format!("{stem}.{extension}")
}

#[cfg(test)]
#[path = "dropped_content_tests.rs"]
mod tests;
