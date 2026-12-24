//! 剪贴板、拖放里交换的东西（[`Transfer`]）按 MIME 怎么写成字节、读回来，对方给了好几种时挑哪种。
//! Wayland、X11 两边一样。

use tondo::{Transfer, TransferKinds};

use crate::drop_reading::{addresses, is_file_contents};

/// 文字的几种叫法，按我们给出、想要的先后。
pub(crate) const TEXT_MIMES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];
pub(crate) const FILES_MIME: &str = "text/uri-list";
/// 图片有好几种格式时先挑它：截图、浏览器复制的图都给。
pub(crate) const PNG_MIME: &str = "image/png";

/// 别的程序给的一种格式最多收这么大，再大的不收：不能为一次粘贴、一次拖放把内存撑爆。
pub(crate) const MAX_RECEIVED_BYTES: usize = 64 * 1024 * 1024;

/// 一份东西按某种叫法写成的字节。
pub(crate) fn encode(transfer: &Transfer, mime: &str) -> Vec<u8> {
    match (transfer, mime) {
        (Transfer::Files(files) | Transfer::Links(files), FILES_MIME)
        | (Transfer::OwnFiles(files), _) => files
            .iter()
            .map(|file| format!("{file}\r\n"))
            .collect::<String>()
            .into_bytes(),
        (Transfer::Files(files) | Transfer::Links(files), _) => files.join("\n").into_bytes(),
        (Transfer::Text(text), _) => text.clone().into_bytes(),
        (Transfer::Image { bytes, .. }, _) => bytes.clone(),
        (Transfer::Formats(formats), _) => formats
            .iter()
            .find(|(offered, _)| offered == mime)
            .expect("只编码 `mimes` 里的格式")
            .1
            .to_vec(),
    }
}

/// [`Transfer::OwnFiles`] 的格式名：带着进程号，另开的一份本程序也不认。
fn own_files_mime() -> String {
    format!("application/x-tondo-own-files-{}", std::process::id())
}

pub(crate) fn is_files(mime: &str) -> bool {
    mime == FILES_MIME || mime == own_files_mime()
}

pub(crate) fn mimes(transfer: &Transfer) -> Vec<String> {
    match transfer {
        Transfer::Text(_) => TEXT_MIMES.map(str::to_owned).to_vec(),
        Transfer::Files(_) | Transfer::Links(_) => std::iter::once(FILES_MIME)
            .chain(TEXT_MIMES)
            .map(str::to_owned)
            .collect(),
        Transfer::OwnFiles(_) => vec![own_files_mime()],
        Transfer::Image { mime, .. } => vec![mime.clone()],
        Transfer::Formats(formats) => formats.iter().map(|(mime, _)| mime.clone()).collect(),
    }
}

/// 别的程序来要 `mime` 这种格式：给它的字节。报过哪些它看得见，照样可能要没报过的，那就没有。
pub(crate) fn requested(transfer: &Transfer, mime: &str) -> Option<Vec<u8>> {
    mimes(transfer)
        .iter()
        .any(|offered| offered == mime)
        .then(|| encode(transfer, mime))
}

/// 对方给的东西里挑一种读：要的里面按文件、图片、文字的先后挑；图片先挑 PNG。
pub(crate) fn pick(offered: &[String], wanted: TransferKinds) -> Option<String> {
    let has = |mime: &str| offered.iter().any(|offer| offer == mime);
    if let (true, Some(files)) = (wanted.files, offered.iter().find(|mime| is_files(mime))) {
        return Some(files.clone());
    }
    if wanted.image {
        let image = if has(PNG_MIME) {
            Some(PNG_MIME)
        } else {
            offered
                .iter()
                .map(String::as_str)
                .find(|mime| is_image(mime))
        };
        if let Some(image) = image {
            return Some(image.to_owned());
        }
    }
    TEXT_MIMES
        .into_iter()
        .filter(|_| wanted.text)
        .find(|mime| has(mime))
        .map(str::to_owned)
}

/// 按格式名读时挑哪一种：`wanted` 里排在最前面、对方也给了的。
pub(crate) fn first_offered(offered: &[String], wanted: &[&str]) -> Option<String> {
    wanted
        .iter()
        .find(|wanted| offered.iter().any(|offer| offer == *wanted))
        .map(|mime| (*mime).to_owned())
}

pub(crate) fn is_image(mime: &str) -> bool {
    mime.starts_with("image/")
}

pub(crate) fn offered(mimes: &[String]) -> TransferKinds {
    let addresses = mimes.iter().any(|mime| mime == FILES_MIME);
    TransferKinds {
        text: mimes.iter().any(|mime| TEXT_MIMES.contains(&mime.as_str())),
        files: mimes.iter().any(|mime| is_files(mime)),
        links: addresses,
        image: mimes
            .iter()
            .any(|mime| is_image(mime) || is_file_contents(mime)),
    }
}

pub(crate) fn decode(bytes: Vec<u8>, mime: &str) -> Transfer {
    if is_image(mime) {
        return Transfer::Image {
            mime: mime.to_owned(),
            bytes,
            name: None,
        };
    }
    match mime {
        mime if is_files(mime) => Transfer::Files(addresses(&bytes)),
        _ => Transfer::Text(String::from_utf8_lossy(&bytes).into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(mimes: &[&str]) -> Vec<String> {
        mimes.iter().map(|mime| (*mime).to_owned()).collect()
    }

    const TEXT: TransferKinds = TransferKinds::TEXT;
    const ANYTHING: TransferKinds = TransferKinds::ANYTHING;

    #[test]
    fn the_receiver_gets_the_first_kind_it_wants_in_files_image_text_order() {
        let copied_image = offer(&["text/html", "image/jpeg", "image/png", "UTF8_STRING"]);
        assert_eq!(pick(&copied_image, ANYTHING).as_deref(), Some("image/png"));
        assert_eq!(pick(&copied_image, TEXT).as_deref(), Some("UTF8_STRING"));
        let jpeg_only = offer(&["image/jpeg"]);
        assert_eq!(pick(&jpeg_only, ANYTHING).as_deref(), Some("image/jpeg"));
        assert_eq!(pick(&jpeg_only, TEXT), None);
        let files = offer(&["text/plain", FILES_MIME, "image/png"]);
        assert_eq!(pick(&files, ANYTHING).as_deref(), Some(FILES_MIME));
    }

    #[test]
    fn formats_written_by_the_app_are_offered_and_read_back_by_name() {
        let written = Transfer::Formats(vec![
            ("UTF8_STRING".to_owned(), (*b"/a").into()),
            (FILES_MIME.to_owned(), (*b"file:///a").into()),
        ]);
        let offered = mimes(&written);
        let mime = first_offered(&offered, &["x-none", FILES_MIME, "UTF8_STRING"]).unwrap();
        assert_eq!(encode(&written, &mime), b"file:///a");
        assert_eq!(requested(&written, "x-none"), None, "没报过的格式");
        assert_eq!(pick(&offered, TEXT).as_deref(), Some("UTF8_STRING"));
        assert_eq!(first_offered(&offered, &["image/png"]), None);
    }

    #[test]
    fn files_only_this_program_can_open_mean_nothing_to_others() {
        let member = vec!["file:///a.zip/member.txt".to_owned()];
        let offer = mimes(&Transfer::OwnFiles(member.clone()));
        assert!(offer
            .iter()
            .all(|mime| mime != FILES_MIME && !TEXT_MIMES.contains(&mime.as_str())));
        assert!(offered(&offer).files && !offered(&offer).links);
        let mime = pick(&offer, ANYTHING).expect("自己认得");
        let bytes = encode(&Transfer::OwnFiles(member.clone()), &mime);
        assert_eq!(decode(bytes, &mime), Transfer::Files(member));
    }

    #[test]
    fn images_pass_through_unchanged() {
        let image = Transfer::Image {
            mime: "image/png".into(),
            bytes: vec![0x89, b'P', b'N', b'G'],
            name: None,
        };
        assert_eq!(mimes(&image), ["image/png"]);
        assert_eq!(decode(encode(&image, "image/png"), "image/png"), image);
        let kinds = offered(&offer(&["image/webp", "text/plain"]));
        assert!(kinds.image && kinds.text && !kinds.files);
    }
}
