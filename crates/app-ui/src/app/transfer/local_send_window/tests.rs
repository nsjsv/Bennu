//! 待发列表与 LocalSend 窗口生命周期。

use std::path::PathBuf;

use super::*;
use crate::app::transfer::StagedTab;

fn browser() -> FileBrowser {
    FileBrowser::new(crate::config::default_user_config()).0
}

fn staged(browser: &FileBrowser) -> &[StagedItem] {
    browser
        .local_send
        .as_ref()
        .map_or(&[], |window| window.staged.as_slice())
}

fn staged_paths(browser: &FileBrowser) -> Vec<PathBuf> {
    staged(browser)
        .iter()
        .map(|item| item.path.clone())
        .collect()
}

fn window(browser: &mut FileBrowser) -> &mut LocalSendWindow {
    browser.local_send.as_mut().expect("LocalSend 窗口开着")
}

#[test]
fn staging_skips_archive_members_and_duplicates_then_opens_the_window() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("a.txt");
    std::fs::write(&file, b"hello").unwrap();
    let archive = directory.path().join("docs.zip");
    std::fs::write(&archive, b"payload").unwrap();
    let member = archive.join("photos/1.txt");
    let mut browser = browser();

    drop(browser.stage_local_send_paths(vec![file.clone(), member, file.clone()]));
    drop(browser.stage_local_send_paths(vec![file.clone(), archive.clone()]));

    // 压缩包文件本身是真文件，可以发；包里的成员不行。
    assert_eq!(staged_paths(&browser), vec![file, archive]);
    assert!(staged(&browser)
        .iter()
        .all(|item| item.size == StagedSize::Measuring));
    assert!(browser.global_error_notification.is_some());
}

#[test]
fn sizes_fill_in_by_path_and_results_for_removed_items_are_dropped() {
    let mut browser = browser();
    drop(browser.stage_local_send_paths(vec![PathBuf::from("/a"), PathBuf::from("/b")]));
    let measured = StagedSize::Measured(RecursiveTotalSize {
        bytes: 7,
        complete: true,
    });

    let of = |path: &str| HashMap::from([(PathBuf::from(path), measured.clone())]);
    browser.accept_staged_sizes(of("/a"));
    browser.remove_staged_item(Path::new("/b"));
    browser.accept_staged_sizes(of("/b"));

    assert_eq!(staged_paths(&browser), vec![PathBuf::from("/a")]);
    assert_eq!(staged(&browser)[0].size, measured);
}

#[test]
fn removing_clearing_and_closing_stop_the_size_measurements() {
    let mut browser = browser();
    drop(browser.stage_local_send_paths(vec![PathBuf::from("/a"), PathBuf::from("/b")]));
    let tokens: Vec<_> = staged(&browser)
        .iter()
        .map(|item| item.measuring.clone())
        .collect();

    browser.remove_staged_item(Path::new("/a"));
    assert!(tokens[0].is_cancelled());
    assert!(!tokens[1].is_cancelled());

    drop(browser.handle_transfer_message(TransferMessage::StagedItemsCleared));
    assert!(tokens[1].is_cancelled());
    assert!(staged(&browser).is_empty());

    drop(browser.stage_local_send_paths(vec![PathBuf::from("/c")]));
    let token = staged(&browser)[0].measuring.clone();
    browser.close_local_send_window();
    assert!(token.is_cancelled());
    assert!(browser.local_send.is_none());
}

#[test]
fn closing_the_window_keeps_sends_that_are_still_running() {
    let mut browser = browser();
    drop(browser.stage_local_send_paths(vec![PathBuf::from("/a")]));
    crate::app::transfer::tests::start_sending(&mut browser, "phone-fp");

    browser.close_local_send_window();

    let phone = crate::app::transfer::tests::sample_device("phone-fp");
    assert_eq!(
        browser.direct_send_to(&phone.fingerprint).unwrap().phase,
        crate::app::transfer::DirectSendPhase::Sending
    );
}

#[test]
fn staged_size_reads_files_and_sums_folders() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("a.txt");
    std::fs::write(&file, b"hello").unwrap();
    let folder = directory.path().join("folder");
    std::fs::create_dir_all(folder.join("inner")).unwrap();
    std::fs::write(folder.join("b.txt"), b"abc").unwrap();
    std::fs::write(folder.join("inner/c.txt"), b"de").unwrap();

    let missing = directory.path().join("missing");
    let added = [&file, &folder, &missing].map(|path| (path.clone(), CancellationToken::new()));

    let (files, folders) = staged_file_sizes(added.to_vec());

    assert_eq!(
        files[&file],
        StagedSize::Measured(RecursiveTotalSize {
            bytes: 5,
            complete: true
        })
    );
    assert!(matches!(files[&missing], StagedSize::Unreadable(_)));
    let [(left, measuring)] = folders.as_slice() else {
        panic!("只剩一个文件夹没量");
    };
    assert_eq!(*left, folder);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    // 文件夹与列表视图同一规则（子文件夹条目自身的大小也算进去，随文件系统而异）。
    let inner_len = std::fs::metadata(folder.join("inner")).unwrap().len();
    assert_eq!(
        runtime.block_on(staged_folder_size(&folder, measuring)),
        StagedSize::Measured(RecursiveTotalSize {
            bytes: 3 + 2 + inner_len,
            complete: true
        })
    );
}

#[test]
fn the_tab_decides_what_the_window_sends() {
    let mut browser = browser();
    drop(browser.stage_local_send_paths(vec![PathBuf::from("/a")]));
    assert_eq!(
        browser.local_send_outgoing(),
        Outgoing::Files(vec![PathBuf::from("/a")])
    );

    drop(browser.handle_transfer_message(TransferMessage::StagedTabSelected(StagedTab::Text)));
    // 文字标签：只有空白时不能发，待发文件不算数。
    window(&mut browser).text = "  \n ".to_owned();
    assert!(!browser.local_send_has_outgoing());
    drop(
        browser.handle_transfer_message(TransferMessage::StagedTextChanged(
            "今晚 8 点\nhttps://x.y".to_owned(),
        )),
    );
    assert!(browser.local_send_has_outgoing());
    assert_eq!(
        browser.local_send_outgoing(),
        Outgoing::Text("今晚 8 点\nhttps://x.y".to_owned())
    );

    drop(browser.handle_transfer_message(TransferMessage::StagedTextChanged(String::new())));
    assert!(window(&mut browser).text.is_empty());
    drop(browser.handle_transfer_message(TransferMessage::StagedTabSelected(StagedTab::Files)));
    assert!(browser.local_send_has_outgoing());
}

#[test]
fn closing_the_window_forgets_the_text_and_returns_to_files() {
    let mut browser = browser();
    drop(browser.open_local_send_window());
    window(&mut browser).tab = StagedTab::Text;
    window(&mut browser).text = "hi".to_owned();

    browser.close_local_send_window();
    drop(browser.open_local_send_window());

    assert_eq!(window(&mut browser).tab, StagedTab::Files);
    assert!(window(&mut browser).text.is_empty());
}
