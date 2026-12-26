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
        (Transfer::Files(files), FILES_MIME) | (Transfer::OwnFiles(files), _) => uri_list(files),
        (Transfer::Links(links), FILES_MIME) => uri_list(links),
        (Transfer::Files(files), _) => files.join("\n").into_bytes(),
        (Transfer::Links(links), _) => links.join("\n").into_bytes(),
        (Transfer::Text(text), _) => text.clone().into_bytes(),
        (Transfer::Image { bytes, .. }, _) => bytes.clone(),
        (Transfer::Formats(formats), _) => formats.write(mime),
    }
}

fn uri_list(addresses: &[String]) -> Vec<u8> {
    addresses
        .iter()
        .map(|address| format!("{address}\r\n"))
        .collect::<String>()
        .into_bytes()
}

/// 自己拖着的文件放在了自己窗口里收文件的地方：手上就有，不写成字节再读回来。
pub(crate) fn own_files(dragged: &Transfer, wanted: TransferKinds) -> Option<Transfer> {
    match dragged {
        Transfer::Files(files) | Transfer::OwnFiles(files) if wanted.files => {
            Some(Transfer::Files(files.clone()))
        }
        Transfer::Files(_)
        | Transfer::OwnFiles(_)
        | Transfer::Text(_)
        | Transfer::Links(_)
        | Transfer::Image { .. }
        | Transfer::Formats(_) => None,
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
        Transfer::Formats(formats) => formats.mimes().to_vec(),
    }
}

/// 别的程序来要 `mime` 这种格式：写出给它的字节的那一步（几万个文件的地址要写一阵，在哪个线程上写由调的定）。
/// 报过哪些它看得见，照样可能要没报过的，那就没有。
pub(crate) fn requested(
    transfer: &Transfer,
    mime: String,
) -> Option<impl FnOnce() -> Vec<u8> + Send + 'static> {
    mimes(transfer).contains(&mime).then(|| {
        let transfer = transfer.clone();
        move || encode(&transfer, &mime)
    })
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
        mime if is_files(mime) => Transfer::Files(addresses(&bytes).into()),
        _ => Transfer::Text(String::from_utf8_lossy(&bytes).into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use tondo::{FileAddresses, Formats};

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
        let written = Transfer::Formats(Formats::new(
            vec!["UTF8_STRING".to_owned(), FILES_MIME.to_owned()],
            |mime| match mime {
                FILES_MIME => b"file:///a".to_vec(),
                _ => b"/a".to_vec(),
            },
        ));
        let offered = mimes(&written);
        let mime = first_offered(&offered, &["x-none", FILES_MIME, "UTF8_STRING"]).unwrap();
        assert_eq!(encode(&written, &mime), b"file:///a");
        let written_for = |mime: &str| requested(&written, mime.to_owned()).map(|write| write());
        assert_eq!(written_for("UTF8_STRING"), Some(b"/a".to_vec()));
        assert_eq!(written_for("x-none"), None, "没报过的格式");
        assert_eq!(pick(&offered, TEXT).as_deref(), Some("UTF8_STRING"));
        assert_eq!(first_offered(&offered, &["image/png"]), None);
    }

    #[test]
    fn files_only_this_program_can_open_mean_nothing_to_others() {
        let member = FileAddresses::from(vec!["file:///a.zip/member.txt".to_owned()]);
        let dragged = Transfer::OwnFiles(member.clone());
        let offer = mimes(&dragged);
        assert!(offer
            .iter()
            .all(|mime| mime != FILES_MIME && !TEXT_MIMES.contains(&mime.as_str())));
        assert!(offered(&offer).files && !offered(&offer).links);
        let mime = pick(&offer, ANYTHING).expect("自己认得");
        let read_back = decode(encode(&dragged, &mime), &mime);
        assert_eq!(read_back, Transfer::Files(member));
        assert_eq!(own_files(&dragged, ANYTHING), Some(read_back));
        assert_eq!(own_files(&dragged, TEXT), None);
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
