//! 文章里的链接通到哪（[`LinkTarget::find`]），打不开时说的话（[`LinkFailure`]），拖进、粘贴进文章的文件写成什么
//! （[`written_files`]）。

use std::ffi::OsStr;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use bennu_localization::tr;
use tondo_ui::markdown::on_the_web;
use tondo_ui::{toast, Toast};
use url::Url;

/// 链接通到的地方。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// 网页、邮件地址，交给默认的程序打开。
    Address(String),
    File(PathBuf),
    Folder(PathBuf),
}

impl LinkTarget {
    /// `article` 里写着的 `link` 通到哪；通不到的是为什么。别的协议（`smb:`、`javascript:`）不替文章打开。
    pub async fn find(article: PathBuf, link: Arc<str>) -> Result<Self, String> {
        let find = tokio::task::spawn_blocking(move || {
            let folder = article.parent().expect("文章是文件，总在一个文件夹里");
            Self::of(folder, &link)
        });
        find.await.map_err(|error| error.to_string())?
    }

    fn of(folder: &Path, link: &str) -> Result<Self, String> {
        if link.is_empty() || link.starts_with('#') {
            return Err(tr!(
                "This link leads to a heading that isn't in this article."
            ));
        }
        if !on_the_web(link) {
            for path in local_paths(folder, link) {
                match std::fs::metadata(&path) {
                    Ok(found) if found.is_dir() => return Ok(Self::Folder(path)),
                    Ok(_) => return Ok(Self::File(path)),
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
        }
        let address = Url::parse("https://localhost").expect("写死的地址是对的");
        // 没写协议的（`//x.y`）当 https。
        let address = address.join(link).map_err(|error| error.to_string())?;
        let has_scheme = Url::parse(link).is_ok() || on_the_web(link);
        match address.scheme() {
            "file" => Err(missing()),
            _ if !has_scheme => Err(missing()),
            "http" | "https" | "mailto" => Ok(Self::Address(address.into())),
            scheme => Err(tr!("Links that start with “%1:” can't be opened.", scheme)),
        }
    }
}

fn missing() -> String {
    tr!("The file this link leads to can't be found.")
}

/// 放在 `folder` 里的文章写着的 `link` 可能是哪几个路径：先照字面读，再当网址的写法读（`%20`、后面跟着 `?…`、`#…`、
/// `file:`）。`..` 照看见的路径往上走，和网址一样；`folder` 是从软链接进来的、那样找不到，再从它真正在的地方往上走。
pub(crate) fn local_paths(folder: &Path, link: &str) -> impl Iterator<Item = PathBuf> {
    let as_address = Url::from_directory_path(folder)
        .expect("文章的路径是绝对的")
        .join(link)
        .ok();
    let as_address = as_address.and_then(|address| address.to_file_path().ok());
    let literal = folder.join(link);
    // 哪一段不在就是没有这个路径，原因由前两个说。
    let resolved = literal.canonicalize().ok();
    [Some(walked(&literal)), as_address, resolved]
        .into_iter()
        .flatten()
}

/// `path` 里的 `..` 都走完。
fn walked(path: &Path) -> PathBuf {
    let mut walked = PathBuf::new();
    for step in path.components() {
        match step {
            Component::ParentDir => {
                walked.pop();
            }
            Component::CurDir => {}
            step @ (Component::RootDir | Component::Normal(_) | Component::Prefix(_)) => {
                walked.push(step);
            }
        }
    }
    walked
}

/// 链接打不开：为什么、第几次、现在说着没有。
#[derive(Clone, Debug, Default)]
pub struct LinkFailure {
    reason: String,
    occurrence: u64,
    shown: bool,
}

impl LinkFailure {
    pub fn tell(&mut self, reason: String) {
        *self = Self {
            reason,
            occurrence: self.occurrence + 1,
            shown: true,
        };
    }

    /// 说够了，收起来。
    pub fn hide(&mut self) {
        self.shown = false;
    }

    /// 窗口底下说的那句；说够了叫 `seen`（里面 [`Self::hide`]）。
    pub fn toast<S: 'static>(&self, seen: impl Fn(&mut S) + 'static) -> Toast<S> {
        toast(self.reason.clone(), self.shown)
            .occurrence(self.occurrence)
            .on_timeout(seen)
    }
}

/// `files`（`file://` 开头的地址）拖进 `article`：图片写成图，别的写成链接，一个一行，地址从文章所在的文件夹算起。
pub fn written_files(article: &Path, files: &[String]) -> String {
    let folder = article.parent().expect("文章是文件，总在一个文件夹里");
    let written: Vec<_> = files.iter().map(|file| written(folder, file)).collect();
    written.join("\n")
}

fn written(folder: &Path, file: &str) -> String {
    let path = Url::parse(file)
        .ok()
        .and_then(|url| url.to_file_path().ok());
    let Some(path) = path else {
        // 不在本机上的：地址照写，点得开。
        return file.to_owned();
    };
    let picture = file_core::media_by_name(&path).image_kind().is_some();
    let (mark, name) = match picture {
        true => ("!", path.file_stem()),
        false => ("", path.file_name()),
    };
    // 根目录没有名字。
    let name = label(name.unwrap_or(path.as_os_str()));
    format!("{mark}[{name}]({})", address(&relative(folder, &path)))
}

/// 从 `folder` 走到 `path`；只有根目录一样的照写整个路径。
fn relative(folder: &Path, path: &Path) -> PathBuf {
    let same = (folder.components())
        .zip(path.components())
        .take_while(|(one, other)| one == other)
        .count();
    if same <= 1 {
        return path.to_path_buf();
    }
    let up = folder.components().skip(same).map(|_| Component::ParentDir);
    let relative: PathBuf = up.chain(path.components().skip(same)).collect();
    match relative.as_os_str().is_empty() {
        true => PathBuf::from("."),
        false => relative,
    }
}

/// 链接里的地址：括号、空格和网址里另有意思的字换成 `%20` 这样，汉字照写。
fn address(path: &Path) -> String {
    let mut address = String::new();
    // 第一段里的冒号会被当成协议。
    let first = path
        .as_os_str()
        .as_bytes()
        .split(|byte| *byte == b'/')
        .next();
    if first.is_some_and(|first| first.contains(&b':')) {
        address.push_str("./");
    }
    let escape = |byte: u8| format!("%{byte:02X}");
    for chunk in path.as_os_str().as_bytes().utf8_chunks() {
        for char in chunk.valid().chars() {
            match char {
                ' ' | '%' | '#' | '?' | '(' | ')' | '<' | '>' | '[' | ']' | '\\' | '"' | '&'
                | '|' | '`' => address.push_str(&escape(char as u8)),
                char if char.is_ascii_control() => address.push_str(&escape(char as u8)),
                char => address.push(char),
            }
        }
        for byte in chunk.invalid() {
            address.push_str(&escape(*byte));
        }
    }
    address
}

/// 方括号里的名字：在 Markdown 里另有意思的字前面加反斜杠。
fn label(name: &OsStr) -> String {
    let name = name.to_string_lossy();
    let mut label = String::with_capacity(name.len());
    let mut before = None;
    let mut chars = name.chars().peekable();
    while let Some(char) = chars.next() {
        let within_word = before.is_some_and(char::is_alphanumeric)
            && chars.peek().is_some_and(|after| after.is_alphanumeric());
        match char {
            '\\' | '`' | '*' | '[' | ']' | '<' | '>' | '&' | '~' | '|' | '^' => label.push('\\'),
            '_' if !within_word => label.push('\\'),
            _ => {}
        }
        // 名字里的换行会把这一行断开。
        label.push(if char.is_control() { ' ' } else { char });
        before = Some(char);
    }
    label
}

#[cfg(test)]
#[path = "article_links_tests.rs"]
mod tests;
