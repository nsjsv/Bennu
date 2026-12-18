//! Tondo 画的窗口交来的放下：地址在这里解析，放进文件夹问移动还是复制；解析不了的不动文件、说出来。

use std::path::PathBuf;

use super::*;
use crate::config;
use crate::model::{FileDropTarget, Message};

#[test]
fn files_dropped_into_a_folder_ask_whether_to_move_or_copy() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.update(Message::FilesDropped(
        FileDropTarget::Directory(PathBuf::from("/workspace/inbox")),
        vec!["file:///home/me/a%20b.txt".to_owned()],
    )));

    let prompt = browser.file_drop_prompt.as_ref().expect("问移动还是复制");
    assert_eq!(prompt.paste_directory, PathBuf::from("/workspace/inbox"));
    assert_eq!(prompt.paths, vec![PathBuf::from("/home/me/a b.txt")]);
}

#[test]
fn a_drop_that_is_not_local_files_moves_nothing() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());

    drop(browser.update(Message::FilesDropped(
        FileDropTarget::Directory(PathBuf::from("/workspace/inbox")),
        vec!["https://example.com/a.txt".to_owned()],
    )));

    assert!(browser.file_drop_prompt.is_none());
    assert!(browser.operation_queue.tasks().is_empty());
    assert!(browser.current_error_notification().is_some());
}
