use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::string::FromUtf8Error;

use thiserror::Error;

use crate::wayland_data_device::{
    SelectionContent, SelectionTarget, WaylandDataDevice, WaylandDataDeviceError, TEXT_MIME_TYPES,
};
use crate::FileAccess;

pub const GNOME_COPIED_FILES_MIME: &str = "x-special/gnome-copied-files";
pub const URI_LIST_MIME: &str = "text/uri-list";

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

/// 剪贴板上的一批文件。以管理员身份看着的文件夹里复制的写成 `admin:///` 地址（同 GNOME
/// 文件）：粘贴的一头据此知道要以管理员身份去读。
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
    #[error("the desktop clipboard is not available")]
    Unavailable,
    #[error(transparent)]
    DataDevice(#[from] WaylandDataDeviceError),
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

pub fn write_file_clipboard(
    device: &WaylandDataDevice,
    selection: &FileClipboardSelection,
) -> Result<(), FileClipboardError> {
    device.write_selection(
        SelectionTarget::Clipboard,
        file_selection_content(selection),
    )?;
    Ok(())
}

/// 把纯文字放进剪贴板（复制路径、校验值；复制文件走 [`write_file_clipboard`]）。
pub fn write_desktop_clipboard_text(
    device: &WaylandDataDevice,
    text: String,
) -> Result<(), FileClipboardError> {
    device.write_selection(SelectionTarget::Clipboard, SelectionContent::text(text))?;
    Ok(())
}

/// 文件放进剪贴板时给的格式：所有文字格式都是明文路径（终端粘贴出来就是路径），`text/uri-list` 是
/// 百分号编码的地址（非 UTF-8 文件名也不丢），`x-special/gnome-copied-files` 带着复制还是剪切。
fn file_selection_content(selection: &FileClipboardSelection) -> SelectionContent {
    SelectionContent::text(serialize_plain_paths(&selection.paths))
        .with_format(
            URI_LIST_MIME,
            uri_list(&selection.paths, selection.access)
                .into_bytes()
                .into(),
        )
        .with_format(
            GNOME_COPIED_FILES_MIME,
            serialize_gnome_copied_files(selection).into_bytes().into(),
        )
}

pub async fn read_desktop_clipboard(
    device: &WaylandDataDevice,
) -> Result<Option<DesktopClipboardContent>, FileClipboardError> {
    let mime_types = device.selection_formats(SelectionTarget::Clipboard).await?;

    if let Some(selection) = read_file_clipboard_from_mime_types(device, &mime_types).await? {
        return Ok(Some(DesktopClipboardContent::Files(selection)));
    }

    if let Some((mime, extension)) = select_image_mime(&mime_types) {
        let bytes = device
            .read_selection(SelectionTarget::Clipboard, mime)
            .await?;
        if !bytes.is_empty() {
            return Ok(Some(DesktopClipboardContent::Image(ClipboardImage::new(
                mime, extension, bytes,
            ))));
        }
    }

    if let Some(mime) = select_text_mime(&mime_types) {
        let text = read_clipboard_text_payload(device, mime).await?;
        if !text.is_empty() {
            return Ok(Some(DesktopClipboardContent::Text(text)));
        }
    }

    Ok(None)
}

async fn read_file_clipboard_from_mime_types(
    device: &WaylandDataDevice,
    mime_types: &[String],
) -> Result<Option<FileClipboardSelection>, FileClipboardError> {
    if mime_types
        .iter()
        .any(|mime_type| mime_type == GNOME_COPIED_FILES_MIME)
    {
        let payload = read_clipboard_text_payload(device, GNOME_COPIED_FILES_MIME).await?;
        let selection = parse_gnome_copied_files(&payload).map_err(|source| {
            FileClipboardError::InvalidPayload {
                mime: GNOME_COPIED_FILES_MIME,
                source,
            }
        })?;
        return Ok(Some(selection));
    }

    if mime_types
        .iter()
        .any(|mime_type| mime_type == URI_LIST_MIME)
    {
        let payload = read_clipboard_text_payload(device, URI_LIST_MIME).await?;
        let (paths, access) =
            parse_uri_list(&payload).map_err(|source| FileClipboardError::InvalidPayload {
                mime: URI_LIST_MIME,
                source,
            })?;
        if paths.is_empty() {
            return Ok(None);
        }
        return Ok(Some(FileClipboardSelection::new(
            FileClipboardOperation::Copy,
            paths,
            access,
        )));
    }

    Ok(None)
}

fn select_image_mime(mime_types: &[String]) -> Option<(&str, &str)> {
    IMAGE_MIME_EXTENSIONS
        .iter()
        .find_map(|(candidate, extension)| {
            mime_types
                .iter()
                .any(|mime_type| mime_type.eq_ignore_ascii_case(candidate))
                .then_some((*candidate, *extension))
        })
}

fn select_text_mime(mime_types: &[String]) -> Option<&str> {
    for candidate in TEXT_MIME_TYPES {
        if let Some(mime_type) = mime_types
            .iter()
            .find(|mime_type| mime_type.eq_ignore_ascii_case(candidate))
        {
            return Some(mime_type.as_str());
        }
    }

    mime_types
        .iter()
        .find(|mime_type| mime_type.to_ascii_lowercase().starts_with("text/plain"))
        .map(String::as_str)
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

pub fn serialize_file_uri_list(paths: &[PathBuf]) -> String {
    uri_list(paths, FileAccess::Own)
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

async fn read_clipboard_text_payload(
    device: &WaylandDataDevice,
    mime: &str,
) -> Result<String, FileClipboardError> {
    let bytes = device
        .read_selection(SelectionTarget::Clipboard, mime)
        .await?;
    String::from_utf8(bytes).map_err(|source| FileClipboardError::NotText {
        mime: mime.to_owned(),
        source,
    })
}

fn path_uri(path: &Path, access: FileAccess) -> String {
    let mut uri = String::from(match access {
        FileAccess::Own => "file://",
        FileAccess::Administrator => "admin://",
    });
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

        let payload = serialize_file_uri_list(&paths);

        assert_eq!(
            payload,
            "file:///tmp/Bennu/a%20b.txt\nfile:///tmp/non-utf8-%FF"
        );
        assert_eq!(parse_file_uri_list(&payload).unwrap(), paths);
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

        let content = file_selection_content(&selection);

        // 终端等只认文字的程序粘贴出来是路径本身，不是 `file:///tmp/a%20b`。
        for text_mime in TEXT_MIME_TYPES {
            assert_eq!(content.bytes(text_mime).as_deref(), Some(&b"/tmp/a b"[..]));
        }
        assert_eq!(
            content.bytes(URI_LIST_MIME).as_deref(),
            Some(&b"file:///tmp/a%20b"[..])
        );
        assert_eq!(
            content.bytes(GNOME_COPIED_FILES_MIME).as_deref(),
            Some(&b"cut\nfile:///tmp/a%20b"[..])
        );
        assert_eq!(content.mime_types().len(), TEXT_MIME_TYPES.len() + 2);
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
    fn image_mime_selection_prefers_png() {
        let mime_types = vec!["text/plain".to_owned(), "image/png".to_owned()];

        let selected = select_image_mime(&mime_types);

        assert_eq!(selected, Some(("image/png", "png")));
    }

    #[test]
    fn text_mime_selection_accepts_plain_with_charset() {
        let mime_types = vec!["text/plain;charset=utf-8".to_owned()];

        let selected = select_text_mime(&mime_types);

        assert_eq!(selected, Some("text/plain;charset=utf-8"));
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
