//! 放下的东西怎么读：一次拖放常常同时给好几种格式，读哪种要看读到的内容。地址列表里是本机文件就是文件
//! （截图工具、看图程序也给图片数据，但该拿原文件）；是网址时浏览器多半同时给了图片数据，图片优先，
//! 认不出是图片再算网址。网址从不去访问。
//!
//! Wayland、X11 都照它一种一种要，读完一种问一次下一步。

use std::io;

use tondo::{DropFailure, Transfer, TransferKinds};

use crate::transfer::{is_files, is_image, PNG_MIME, TEXT_MIMES};

/// 程序把一个文件的内容直接给出来的格式（浏览器拖图片时给原图），后面可以跟 `;name="…"`。
const FILE_CONTENTS_MIME: &str = "application/octet-stream";

pub(crate) struct DropReading {
    /// 还没读的，排在前面的先读。
    waiting: Vec<String>,
    wanted: TransferKinds,
    /// 地址列表里读到的网址：后面的图片认不出来时用它们。
    links: Option<Vec<String>>,
}

pub(crate) enum DropStep {
    Read(String),
    Finished(Result<Transfer, DropFailure>),
}

impl DropReading {
    /// 对方给的 `offered` 里要的（`wanted`）怎么读、先读哪种；一种要的都没有时是 `None`。
    pub(crate) fn start(offered: &[String], wanted: TransferKinds) -> Option<(Self, String)> {
        let given = |mime: &&str| offered.iter().any(|offer| offer == *mime);
        let addresses = offered
            .iter()
            .map(String::as_str)
            .filter(|mime| is_files(mime) && (wanted.files || wanted.links));
        let images = std::iter::once(PNG_MIME).filter(given).chain(
            offered
                .iter()
                .map(String::as_str)
                .filter(|mime| is_image(mime) && *mime != PNG_MIME),
        );
        let file_contents = offered
            .iter()
            .map(String::as_str)
            .filter(|mime| is_file_contents(mime));
        let text = TEXT_MIMES.into_iter().find(given).filter(|_| wanted.text);
        let mut waiting: Vec<String> = addresses
            .chain(images.chain(file_contents).filter(|_| wanted.image))
            .chain(text)
            .map(str::to_owned)
            .collect();
        if waiting.is_empty() {
            return None;
        }
        let first = waiting.remove(0);
        let reading = Self {
            waiting,
            wanted,
            links: None,
        };
        Some((reading, first))
    }

    /// 读到了 `mime` 的 `bytes`（对方说有却没给的算空的）：成了，或者接着读哪种。
    pub(crate) fn accept(&mut self, mime: &str, bytes: Vec<u8>) -> DropStep {
        if is_files(mime) {
            let addresses = addresses(&bytes);
            let files = addresses.iter().filter(|line| is_file(line)).count();
            if self.wanted.files && files > 0 && files == addresses.len() {
                return DropStep::Finished(Ok(Transfer::Files(addresses.into())));
            }
            // 文件和网址混着的不收，免得一半当文件拷、一半丢掉。
            if self.wanted.links && files == 0 && !addresses.is_empty() {
                self.links = Some(addresses);
            }
            return self.next();
        }
        if TEXT_MIMES.contains(&mime) {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if text.trim().is_empty() {
                return self.next();
            }
            return DropStep::Finished(Ok(Transfer::Text(text)));
        }
        match image_mime(&bytes) {
            Some(real) => DropStep::Finished(Ok(Transfer::Image {
                mime: real.to_owned(),
                name: file_contents_name(mime),
                bytes,
            })),
            None => self.next(),
        }
    }

    /// 这种不成，读下一种。已经读到网址的不再读文字：多半只是同一个网址。
    fn next(&mut self) -> DropStep {
        if self.links.is_some() {
            self.waiting
                .retain(|mime| !TEXT_MIMES.contains(&mime.as_str()));
        }
        if !self.waiting.is_empty() {
            return DropStep::Read(self.waiting.remove(0));
        }
        DropStep::Finished(match self.links.take() {
            Some(links) => Ok(Transfer::Links(links)),
            None => Err(DropFailure::NothingWanted),
        })
    }
}

/// 对方给的读不下去、大得收不下。
pub(crate) fn unread(error: io::Error) -> DropFailure {
    match error.kind() {
        io::ErrorKind::FileTooLarge => DropFailure::TooLarge,
        _ => DropFailure::Unreadable(error.to_string()),
    }
}

/// 地址列表：一行一个，`#` 开头的是注释。
pub(crate) fn addresses(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn is_file(address: &str) -> bool {
    address
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"))
}

/// 对方直接给出文件内容的格式。
pub(crate) fn is_file_contents(mime: &str) -> bool {
    let base = mime.split_once(';').map_or(mime, |(base, _)| base);
    base.trim() == FILE_CONTENTS_MIME
}

/// `application/octet-stream;name="a.jpg"` 里对方起的名字。
fn file_contents_name(mime: &str) -> Option<String> {
    mime.split(';')
        .skip(1)
        .filter_map(|parameter| parameter.trim().strip_prefix("name="))
        .map(|name| name.trim_matches('"').to_owned())
        .find(|name| !name.is_empty())
}

/// 按文件头认图片格式：对方说的格式和给的内容常常对不上。
fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    let starts = |magic: &[u8]| bytes.starts_with(magic);
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some(PNG_MIME)
    } else if starts(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && starts(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && matches!(&bytes[8..12], b"avif" | b"avis")
    {
        Some("image/avif")
    } else if starts(b"BM") && bytes.len() >= 14 {
        Some("image/bmp")
    } else if starts(b"II*\0") || starts(b"MM\0*") {
        Some("image/tiff")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::FILES_MIME;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const NAMED: &str = "application/octet-stream;name=\"photo.php\"";

    /// 按读法一步一步读，`given` 是这次拖放各格式给的内容。
    fn read(wanted: TransferKinds, given: &[(&str, &[u8])]) -> Result<Transfer, DropFailure> {
        let offered: Vec<String> = given.iter().map(|(mime, _)| (*mime).to_owned()).collect();
        let (mut reading, mut mime) = DropReading::start(&offered, wanted).expect("有一种是要的");
        loop {
            let (_, bytes) = given
                .iter()
                .find(|(offered, _)| *offered == mime)
                .expect("只读给了的");
            match reading.accept(&mime, bytes.to_vec()) {
                DropStep::Read(next) => mime = next,
                DropStep::Finished(read) => return read,
            }
        }
    }

    #[test]
    fn local_files_win_over_the_picture_offered_with_them() {
        let shot = [
            (PNG_MIME, PNG),
            (FILES_MIME, b"file:///home/me/shot.png\r\n".as_slice()),
        ];
        let files = Transfer::Files(vec!["file:///home/me/shot.png".into()].into());
        assert_eq!(read(TransferKinds::ANYTHING, &shot), Ok(files.clone()));
        assert_eq!(read(TransferKinds::FILES, &shot), Ok(files));
    }

    #[test]
    fn a_browser_picture_is_the_picture_and_its_address_only_when_that_fails() {
        let address = b"https://example.com/photo.php\r\n".as_slice();
        let text = ("text/plain", address);
        let picture = |bytes| [(FILES_MIME, address), text, ("image/webp", bytes)];
        assert_eq!(
            read(TransferKinds::ANYTHING, &picture(PNG)),
            Ok(Transfer::Image {
                mime: PNG_MIME.into(),
                bytes: PNG.to_vec(),
                name: None,
            }),
            "格式按内容认",
        );
        assert_eq!(
            read(TransferKinds::ANYTHING, &picture(b"not a picture")),
            Ok(Transfer::Links(
                vec!["https://example.com/photo.php".into()]
            )),
        );
        let original = [
            (FILES_MIME, address),
            (NAMED, b"\xff\xd8\xff\xe0".as_slice()),
        ];
        assert_eq!(
            read(TransferKinds::ANYTHING, &original),
            Ok(Transfer::Image {
                mime: "image/jpeg".into(),
                bytes: b"\xff\xd8\xff\xe0".to_vec(),
                name: Some("photo.php".into()),
            })
        );
    }

    #[test]
    fn places_that_only_take_files_or_text_never_get_anything_else() {
        let link = [
            (FILES_MIME, b"https://example.com/\n".as_slice()),
            ("text/plain", b"https://example.com/"),
        ];
        assert_eq!(
            read(TransferKinds::FILES, &link),
            Err(DropFailure::NothingWanted)
        );
        assert_eq!(
            read(TransferKinds::TEXT_AND_FILES, &link),
            Ok(Transfer::Text("https://example.com/".into())),
            "网址拖进输入框是文字",
        );
        let mixed = [(FILES_MIME, b"file:///a\nhttps://example.com/".as_slice())];
        assert_eq!(
            read(TransferKinds::ANYTHING, &mixed),
            Err(DropFailure::NothingWanted)
        );
        let html = ["text/html".to_owned()];
        assert!(DropReading::start(&html, TransferKinds::ANYTHING).is_none());
    }
}
