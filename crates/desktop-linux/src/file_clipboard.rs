use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::string::FromUtf8Error;

use thiserror::Error;

use crate::FileAccess;

pub const GNOME_COPIED_FILES_MIME: &str = "x-special/gnome-copied-files";
pub const URI_LIST_MIME: &str = "text/uri-list";
/// 只说是不是剪切的一种格式，文件在旁边的 `text/uri-list` 里：有的程序不给、也不认
/// [`GNOME_COPIED_FILES_MIME`]，剪切只看这个。
pub const CUT_SELECTION_MIME: &str = "application/x-kde-cutselection";

/// 文字的几种叫法，按给出、想要的先后。
const TEXT_MIME_TYPES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];

const IMAGE_MIME_EXTENSIONS: [(&str, &str); 5] = [
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/webp", "webp"),
    ("image/bmp", "bmp"),
    ("image/tiff", "tiff"),
];
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileClipboardOperation {
    Copy,
    Move,
}

impl FileClipboardOperation {
    /// [`CUT_SELECTION_MIME`] 的字节：第一个是 `1` 就是剪切。
    pub fn from_cut_selection(bytes: &[u8]) -> Self {
        match bytes.first() {
            Some(b'1') => Self::Move,
            _ => Self::Copy,
        }
    }

    fn cut_selection(self) -> &'static str {
        match self {
            Self::Copy => "0",
            Self::Move => "1",
        }
    }
}

/// 剪贴板上的一批文件。以管理员身份看着的文件夹里复制的写成 `admin:///` 地址：
/// 粘贴的一头据此知道要以管理员身份去读。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileClipboardSelection {
    pub operation: FileClipboardOperation,
    pub paths: Vec<PathBuf>,
    pub access: FileAccess,
}

impl FileClipboardSelection {
    pub fn new(operation: FileClipboardOperation, paths: Vec<PathBuf>, access: FileAccess) -> Self {
        Self {
            operation,
            paths,
            access,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopClipboardContent {
    Files(FileClipboardSelection),
    Text(String),
    Image(ClipboardImage),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardImage {
    pub mime: String,
    pub extension: String,
    pub bytes: Vec<u8>,
}

impl ClipboardImage {
    pub fn new(mime: impl Into<String>, extension: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            mime: mime.into(),
            extension: extension.into(),
            bytes,
        }
    }
}

#[derive(Debug, Error)]
pub enum FileClipboardError {
    #[error("the clipboard's {mime} is not UTF-8 text: {source}")]
    NotText {
        mime: String,
        #[source]
        source: FromUtf8Error,
    },
    #[error("clipboard payload for {mime} is invalid: {source}")]
    InvalidPayload {
        mime: &'static str,
        #[source]
        source: FileClipboardPayloadError,
    },
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FileClipboardPayloadError {
    #[error("unsupported clipboard operation {operation:?}")]
    UnsupportedOperation { operation: String },
    #[error("unsupported file URI {uri:?}")]
    UnsupportedUri { uri: String },
    #[error("invalid percent encoding {sequence:?}")]
    InvalidPercentEncoding { sequence: String },
    #[error("clipboard selection does not contain any file paths")]
    EmptySelection,
}

/// 读剪贴板时要哪几种，排在前面的优先：文件（带复制还是剪切的那种先）、图片、文字。对方给的那一种
/// 读回来交给 [`parse_desktop_clipboard`]。
pub const DESKTOP_CLIPBOARD_MIMES: [&str; 12] = [
    GNOME_COPIED_FILES_MIME,
    URI_LIST_MIME,
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/bmp",
    "image/tiff",
    TEXT_MIME_TYPES[0],
    TEXT_MIME_TYPES[1],
    TEXT_MIME_TYPES[2],
    TEXT_MIME_TYPES[3],
    TEXT_MIME_TYPES[4],
];

/// 剪贴板里 `mime`（[`DESKTOP_CLIPBOARD_MIMES`] 之一）这一份算什么；空的是 `None`。
pub fn parse_desktop_clipboard(
    mime: &str,
    bytes: Vec<u8>,
) -> Result<Option<DesktopClipboardContent>, FileClipboardError> {
    if bytes.is_empty() {
        return Ok(None);
    }
    let image = IMAGE_MIME_EXTENSIONS
        .iter()
        .find(|(candidate, _)| *candidate == mime);
    if let Some((mime, extension)) = image {
        return Ok(Some(DesktopClipboardContent::Image(ClipboardImage::new(
            *mime, *extension, bytes,
        ))));
    }
    let text = String::from_utf8(bytes).map_err(|source| FileClipboardError::NotText {
        mime: mime.to_owned(),
        source,
    })?;
    let selection = match mime {
        GNOME_COPIED_FILES_MIME => parse_gnome_copied_files(&text).map_err(|source| {
            FileClipboardError::InvalidPayload {
                mime: GNOME_COPIED_FILES_MIME,
                source,
            }
        })?,
        URI_LIST_MIME => {
            let (paths, access) =
                parse_uri_list(&text).map_err(|source| FileClipboardError::InvalidPayload {
                    mime: URI_LIST_MIME,
                    source,
                })?;
            if paths.is_empty() {
                return Ok(None);
            }
            FileClipboardSelection::new(FileClipboardOperation::Copy, paths, access)
        }
        _ => return Ok(Some(DesktopClipboardContent::Text(text))),
    };
    Ok(Some(DesktopClipboardContent::Files(selection)))
}

/// 文件放进剪贴板时给的格式：所有文字格式都是明文路径（终端粘贴出来就是路径），`text/uri-list` 是
/// 百分号编码的地址（非 UTF-8 文件名也不丢），`x-special/gnome-copied-files` 带着复制还是剪切，
/// 只认 [`CUT_SELECTION_MIME`] 的程序看它。
pub const FILE_CLIPBOARD_MIMES: [&str; 8] = [
    TEXT_MIME_TYPES[0],
    TEXT_MIME_TYPES[1],
    TEXT_MIME_TYPES[2],
    TEXT_MIME_TYPES[3],
    TEXT_MIME_TYPES[4],
    URI_LIST_MIME,
    GNOME_COPIED_FILES_MIME,
    CUT_SELECTION_MIME,
];

/// `selection` 按 `mime`（[`FILE_CLIPBOARD_MIMES`] 之一）写成的字节。
pub fn file_clipboard_bytes(selection: &FileClipboardSelection, mime: &str) -> Vec<u8> {
    let text = match mime {
        URI_LIST_MIME => uri_list(&selection.paths, selection.access),
        GNOME_COPIED_FILES_MIME => serialize_gnome_copied_files(selection),
        CUT_SELECTION_MIME => selection.operation.cut_selection().to_owned(),
        _ => serialize_plain_paths(&selection.paths),
    };
    text.into_bytes()
}

pub fn serialize_gnome_copied_files(selection: &FileClipboardSelection) -> String {
    let mut payload = match selection.operation {
        FileClipboardOperation::Copy => String::from("copy\n"),
        FileClipboardOperation::Move => String::from("cut\n"),
    };
    payload.push_str(&uri_list(&selection.paths, selection.access));
    payload
}

pub fn parse_gnome_copied_files(
    payload: &str,
) -> Result<FileClipboardSelection, FileClipboardPayloadError> {
    let mut lines = payload.lines();
    let operation = match lines.next().map(str::trim) {
        Some("copy") => FileClipboardOperation::Copy,
        Some("cut") => FileClipboardOperation::Move,
        Some(operation) => {
            return Err(FileClipboardPayloadError::UnsupportedOperation {
                operation: operation.to_owned(),
            })
        }
        None => return Err(FileClipboardPayloadError::EmptySelection),
    };

    let paths_payload = lines.collect::<Vec<_>>().join("\n");
    let (paths, access) = parse_uri_list(&paths_payload)?;
    if paths.is_empty() {
        return Err(FileClipboardPayloadError::EmptySelection);
    }

    Ok(FileClipboardSelection::new(operation, paths, access))
}

/// 每个文件的 `file:` 地址（拖放）。
pub fn file_uris(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| path_uri(path, FileAccess::Own))
        .collect()
}

fn uri_list(paths: &[PathBuf], access: FileAccess) -> String {
    paths
        .iter()
        .map(|path| path_uri(path, access))
        .collect::<Vec<_>>()
        .join("\n")
}

/// text/plain 是文本 MIME，非 UTF-8 文件名按 lossy 处理；
/// 字节级精确表示由百分号编码的 `text/uri-list` 承担。
fn serialize_plain_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 只认 `file:` 地址（拖放、书签）。
pub fn parse_file_uri_list(payload: &str) -> Result<Vec<PathBuf>, FileClipboardPayloadError> {
    uri_lines(payload).map(parse_file_uri).collect()
}

/// 剪贴板上的地址：都是 `file:`，或都是 `admin:///`（一批里两样混着的不收）。
fn parse_uri_list(payload: &str) -> Result<(Vec<PathBuf>, FileAccess), FileClipboardPayloadError> {
    let mut access = None;
    let mut paths = Vec::new();
    for uri in uri_lines(payload) {
        let (path, this_access) = match uri.strip_prefix("admin://") {
            Some(rest) if rest.starts_with('/') => {
                (percent_decoded_path(rest)?, FileAccess::Administrator)
            }
            Some(_) => {
                return Err(FileClipboardPayloadError::UnsupportedUri {
                    uri: uri.to_owned(),
                })
            }
            None => (parse_file_uri(uri)?, FileAccess::Own),
        };
        if *access.get_or_insert(this_access) != this_access {
            return Err(FileClipboardPayloadError::UnsupportedUri {
                uri: uri.to_owned(),
            });
        }
        paths.push(path);
    }
    Ok((paths, access.unwrap_or(FileAccess::Own)))
}

fn uri_lines(payload: &str) -> impl Iterator<Item = &str> {
    payload
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

fn path_uri(path: &Path, access: FileAccess) -> String {
    let scheme = match access {
        FileAccess::Own => "file://",
        FileAccess::Administrator => "admin://",
    };
    let mut uri = String::with_capacity(scheme.len() + path.as_os_str().len());
    uri.push_str(scheme);
    for byte in path.as_os_str().as_bytes() {
        match *byte {
            b'/' | b'-' | b'.' | b'_' | b'~' => uri.push(*byte as char),
            b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => uri.push(*byte as char),
            byte => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

fn parse_file_uri(uri: &str) -> Result<PathBuf, FileClipboardPayloadError> {
    let path = if let Some(rest) = uri.strip_prefix("file://localhost") {
        rest
    } else if let Some(rest) = uri.strip_prefix("file://") {
        if !rest.starts_with('/') {
            return Err(FileClipboardPayloadError::UnsupportedUri {
                uri: uri.to_owned(),
            });
        }
        rest
    } else if let Some(rest) = uri.strip_prefix("file:") {
        if !rest.starts_with('/') {
            return Err(FileClipboardPayloadError::UnsupportedUri {
                uri: uri.to_owned(),
            });
        }
        rest
    } else {
        return Err(FileClipboardPayloadError::UnsupportedUri {
            uri: uri.to_owned(),
        });
    };

    percent_decoded_path(path)
}

fn percent_decoded_path(path: &str) -> Result<PathBuf, FileClipboardPayloadError> {
    let bytes = percent_decode_path(path)?;
    Ok(PathBuf::from(OsString::from_vec(bytes)))
}

fn percent_decode_path(text: &str) -> Result<Vec<u8>, FileClipboardPayloadError> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }

        if index + 2 >= bytes.len() {
            return Err(FileClipboardPayloadError::InvalidPercentEncoding {
                sequence: String::from_utf8_lossy(&bytes[index..]).into_owned(),
            });
        }
        let Some(high) = hex_value(bytes[index + 1]) else {
            return Err(FileClipboardPayloadError::InvalidPercentEncoding {
                sequence: String::from_utf8_lossy(&bytes[index..index + 3]).into_owned(),
            });
        };
        let Some(low) = hex_value(bytes[index + 2]) else {
            return Err(FileClipboardPayloadError::InvalidPercentEncoding {
                sequence: String::from_utf8_lossy(&bytes[index..index + 3]).into_owned(),
            });
        };
        decoded.push((high << 4) | low);
        index += 3;
    }
    Ok(decoded)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_list_round_trips_spaces_and_non_utf8_bytes() {
        let paths = vec![
            PathBuf::from("/tmp/Bennu/a b.txt"),
            PathBuf::from(OsString::from_vec(b"/tmp/non-utf8-\xFF".to_vec())),
        ];

        let uris = file_uris(&paths);

        assert_eq!(
            uris,
            ["file:///tmp/Bennu/a%20b.txt", "file:///tmp/non-utf8-%FF"]
        );
        assert_eq!(parse_file_uri_list(&uris.join("\n")).unwrap(), paths);
    }

    #[test]
    fn uri_list_ignores_empty_lines_and_comments() {
        let payload = "# comment\n\nfile:///tmp/a%20b\r\n";

        let paths = parse_file_uri_list(payload).unwrap();

        assert_eq!(paths, vec![PathBuf::from("/tmp/a b")]);
    }

    #[test]
    fn gnome_copied_files_parses_cut_operation() {
        let selection = parse_gnome_copied_files("cut\nfile:///tmp/a\nfile:///tmp/b").unwrap();

        assert_eq!(selection.operation, FileClipboardOperation::Move);
        assert_eq!(
            selection.paths,
            vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")]
        );
    }

    #[test]
    fn files_copied_as_administrator_travel_as_admin_addresses() {
        let selection = FileClipboardSelection::new(
            FileClipboardOperation::Move,
            vec![PathBuf::from("/root/a b")],
            FileAccess::Administrator,
        );
        let payload = serialize_gnome_copied_files(&selection);
        assert_eq!(payload, "cut\nadmin:///root/a%20b");
        assert_eq!(parse_gnome_copied_files(&payload).unwrap(), selection);
        // 一批里两样混着的、带主机的不收；拖放、书签只认 file:。
        assert!(parse_gnome_copied_files("copy\nadmin:///root/a\nfile:///tmp/b").is_err());
        assert!(parse_gnome_copied_files("copy\nadmin://host/root").is_err());
        assert!(parse_file_uri_list("admin:///root/a").is_err());
    }

    #[test]
    fn gnome_copied_files_serializes_copy_operation() {
        let selection = FileClipboardSelection::new(
            FileClipboardOperation::Copy,
            vec![PathBuf::from("/tmp/a b")],
            FileAccess::Own,
        );

        let payload = serialize_gnome_copied_files(&selection);

        assert_eq!(payload, "copy\nfile:///tmp/a%20b");
    }

    #[test]
    fn file_clipboard_offers_plain_uri_and_gnome_payloads() {
        let selection = FileClipboardSelection::new(
            FileClipboardOperation::Move,
            vec![PathBuf::from("/tmp/a b")],
            FileAccess::Own,
        );

        // 终端等只认文字的程序粘贴出来是路径本身，不是 `file:///tmp/a%20b`。
        for text_mime in TEXT_MIME_TYPES {
            assert_eq!(file_clipboard_bytes(&selection, text_mime), b"/tmp/a b");
        }
        assert_eq!(
            file_clipboard_bytes(&selection, URI_LIST_MIME),
            b"file:///tmp/a%20b"
        );
        assert_eq!(
            file_clipboard_bytes(&selection, GNOME_COPIED_FILES_MIME),
            b"cut\nfile:///tmp/a%20b"
        );
    }

    #[test]
    fn the_cut_mark_beside_the_addresses_reads_back_as_written() {
        for operation in [FileClipboardOperation::Copy, FileClipboardOperation::Move] {
            let selection =
                FileClipboardSelection::new(operation, vec!["/tmp/a".into()], FileAccess::Own);
            let mark = file_clipboard_bytes(&selection, CUT_SELECTION_MIME);
            assert_eq!(FileClipboardOperation::from_cut_selection(&mark), operation);
        }
    }

    #[test]
    fn plain_paths_join_with_lossy_decoding() {
        let paths = vec![
            PathBuf::from("/tmp/a b"),
            PathBuf::from(OsString::from_vec(b"/tmp/non-utf8-\xFF".to_vec())),
        ];

        let payload = serialize_plain_paths(&paths);

        assert_eq!(payload, "/tmp/a b\n/tmp/non-utf8-\u{FFFD}");
    }

    #[test]
    fn each_clipboard_format_reads_back_as_what_it_carries() {
        let selection = FileClipboardSelection::new(
            FileClipboardOperation::Move,
            vec![PathBuf::from("/root/a b")],
            FileAccess::Administrator,
        );
        let read = |mime: &str| {
            parse_desktop_clipboard(mime, file_clipboard_bytes(&selection, mime)).unwrap()
        };
        // 排在最前面的那种带着剪切和管理员身份。
        assert_eq!(
            read(DESKTOP_CLIPBOARD_MIMES[0]),
            Some(DesktopClipboardContent::Files(selection.clone()))
        );
        assert_eq!(
            read("UTF8_STRING"),
            Some(DesktopClipboardContent::Text("/root/a b".to_owned()))
        );
        assert_eq!(
            parse_desktop_clipboard("image/png", vec![1]).unwrap(),
            Some(DesktopClipboardContent::Image(ClipboardImage::new(
                "image/png",
                "png",
                vec![1]
            )))
        );
        assert_eq!(
            parse_desktop_clipboard("image/png", Vec::new()).unwrap(),
            None
        );
    }

    #[test]
    fn remote_file_uri_is_rejected() {
        let error = parse_file_uri_list("file://example.test/tmp/a").unwrap_err();

        assert!(matches!(
            error,
            FileClipboardPayloadError::UnsupportedUri { .. }
        ));
    }
}
