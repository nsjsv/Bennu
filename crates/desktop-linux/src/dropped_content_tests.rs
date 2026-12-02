use super::*;

const INTERNAL: &str = "application/x-test-internal";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

fn offered(mimes: &[&str]) -> Vec<String> {
    mimes.iter().map(|mime| (*mime).to_owned()).collect()
}

/// 按读法一步一步读，`payloads` 是这次拖放各格式给的内容。
fn drop_reading(mimes: &[&str], payloads: &[(&str, &[u8])]) -> Result<DroppedPayload, String> {
    let (mut reading, mut mime) =
        DropReading::start(&offered(mimes), INTERNAL, DropAcceptance::FilesAndContent)
            .expect("accepted");
    loop {
        let data = payloads
            .iter()
            .find(|(offered, _)| *offered == mime)
            .map(|(_, data)| *data)
            .unwrap_or_default();
        match reading.accept(&mime, data, INTERNAL) {
            DropStep::Read(next) => mime = next,
            DropStep::Finished(result) => return result,
        }
    }
}

#[test]
fn files_from_a_file_manager_or_a_screenshot_tool_are_copied_not_saved_as_data() {
    let result = drop_reading(
        &["image/png", "text/uri-list"],
        &[
            ("image/png", PNG),
            ("text/uri-list", b"file:///home/me/shot.png\r\n"),
        ],
    );
    assert!(matches!(
        result,
        Ok(DroppedPayload::Files(selection)) if selection.paths == vec![PathBuf::from("/home/me/shot.png")]
    ));
}

#[test]
fn a_browser_image_is_saved_as_the_image_and_its_address_is_the_fallback() {
    let browser = ["text/uri-list", "text/plain", "image/png"];
    let address: &[u8] = b"https://example.com/cat.png\r\n";
    assert!(matches!(
        drop_reading(&browser, &[("text/uri-list", address), ("image/png", PNG)]),
        Ok(DroppedPayload::Content(DroppedContent::Image {
            extension: "png",
            ..
        }))
    ));
    // 图片读不出来：存网址，不存成文字。
    assert_eq!(
        drop_reading(
            &browser,
            &[("text/uri-list", address), ("image/png", b"not an image")]
        ),
        Ok(DroppedPayload::Content(DroppedContent::WebLinks(vec![
            "https://example.com/cat.png".to_owned()
        ])))
    );
}

#[test]
fn an_image_file_offered_with_its_name_keeps_the_name_with_the_real_extension() {
    let result = drop_reading(
        &[
            "text/uri-list",
            "application/octet-stream;name=\"photo.php\"",
        ],
        &[
            ("text/uri-list", b"https://example.com/photo.php"),
            (
                "application/octet-stream;name=\"photo.php\"",
                b"\xff\xd8\xff\xe0 jpeg",
            ),
        ],
    );
    assert!(matches!(
        result,
        Ok(DroppedPayload::Content(DroppedContent::NamedFile { name, .. })) if name == "photo.jpg"
    ));
}

#[test]
fn links_are_never_fetched_and_only_plain_web_addresses_count() {
    assert_eq!(
        drop_reading(
            &["text/uri-list", "text/plain"],
            &[(
                "text/uri-list",
                b"https://example.com/a\nhttp://example.org/b\n"
            )]
        ),
        Ok(DroppedPayload::Content(DroppedContent::WebLinks(vec![
            "https://example.com/a".to_owned(),
            "http://example.org/b".to_owned(),
        ])))
    );
    assert_eq!(web_link("https://user:secret@example.com/"), None);
    assert_eq!(web_link("ftp://example.com/"), None);
    assert_eq!(web_link("https://example.com/ a"), None);
    // 文件和网址混在一起的不收，一个都不拷。
    assert!(drop_reading(
        &["text/uri-list"],
        &[("text/uri-list", b"file:///etc/passwd\nhttps://example.com/")]
    )
    .is_err());
}

#[test]
fn selected_text_is_saved_as_text_and_a_lone_address_as_a_link() {
    assert_eq!(
        drop_reading(
            &["text/html", "text/plain;charset=utf-8"],
            &[("text/plain;charset=utf-8", "一段话\nsecond line".as_bytes())]
        ),
        Ok(DroppedPayload::Content(DroppedContent::Text(
            "一段话\nsecond line".to_owned()
        )))
    );
    assert_eq!(
        drop_reading(
            &["text/plain"],
            &[("text/plain", b" https://example.com/x \n")]
        ),
        Ok(DroppedPayload::Content(DroppedContent::WebLinks(vec![
            "https://example.com/x".to_owned()
        ])))
    );
    // 只给文字的程序拖文件：仍是文件。
    assert!(matches!(
        drop_reading(&["text/plain"], &[("text/plain", b"file:///tmp/a%20b")]),
        Ok(DroppedPayload::Files(selection)) if selection.paths == vec![PathBuf::from("/tmp/a b")]
    ));
}

#[test]
fn our_own_drags_move_and_nothing_usable_is_refused() {
    assert!(matches!(
        drop_reading(&[INTERNAL, "text/uri-list"], &[(INTERNAL, b"file:///tmp/a")]),
        Ok(DroppedPayload::Files(selection)) if selection.operation == FileClipboardOperation::Move
    ));
    assert!(DropReading::start(
        &offered(&["text/html", "application/pdf"]),
        INTERNAL,
        DropAcceptance::FilesAndContent
    )
    .is_none());
}

#[test]
fn a_link_file_holds_only_the_address_and_never_runs_anything() {
    let entry = web_link_desktop_entry("https://example.com/a?b=c", "example.com");
    assert!(entry.contains("Type=Link"));
    assert!(!entry.contains("Exec"));
    assert_eq!(
        web_link_of_desktop_entry(&entry).as_deref(),
        Some("https://example.com/a?b=c")
    );
    // 程序启动器、带 Exec 的、不是网页地址的都不当链接打开。
    for other in [
        "[Desktop Entry]\nType=Application\nExec=rm -rf ~\nName=x\n",
        "[Desktop Entry]\nType=Link\nURL=https://example.com\nExec=sh\n",
        "[Desktop Entry]\nType=Link\nURL=file:///etc/passwd\n",
        "not a desktop entry",
    ] {
        assert_eq!(web_link_of_desktop_entry(other), None, "{other}");
    }
}
