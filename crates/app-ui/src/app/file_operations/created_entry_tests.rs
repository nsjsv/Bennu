use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::*;
use crate::app::task_driving_tests::drive;
use crate::config;
use crate::model::{AwaitedEntries, DirectoryCollectionPhase, PrebuiltDirectoryDiscovery};

/// 读好了 `folder`。
async fn browsing(folder: &Path) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let read = file_core::discover_directory_with_progress(
        folder,
        file_core::ScanOptions::default(),
        Default::default(),
        |_| {},
    );
    let read = PrebuiltDirectoryDiscovery::build(read.await.unwrap());
    let tab = browser.tab_mut();
    tab.location = BrowserLocation::Directory(folder.to_path_buf());
    tab.directory_collection_phase = DirectoryCollectionPhase::Ready;
    tab.entries = read.display_entries;
    tab.listing_source = Some(read.source);
    browser
}

/// 新建文件夹 `parent/names` 做完那一刻：建好的叶子是 `leaf`。
fn just_created(
    browser: &mut FileBrowser,
    parent: &Path,
    name: &str,
    leaf: &Path,
) -> Task<Message> {
    let names = vec![name.to_owned()];
    let task_id = browser
        .operation_queue
        .enqueue(QueuedFileOperation::CreateDirectories {
            parent: parent.to_path_buf(),
            names: names.clone(),
            gather_sources: Vec::new(),
        });
    std::fs::create_dir_all(leaf).unwrap();
    browser.accept_file_operation_finished(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::CreateDirectories {
            parent: parent.to_path_buf(),
            leaves: names,
            leaf_paths: vec![leaf.to_path_buf()],
            created: vec![leaf.to_path_buf()],
            moved: Vec::new(),
        }),
    )
}

/// "foo" 已被占用，执行端续编号建成了 "foo 2"。
#[tokio::test]
async fn advanced_new_folder_renames_the_leaf_it_actually_created() {
    let workspace = tempfile::tempdir().unwrap();
    let mut browser = browsing(workspace.path()).await;
    let created = workspace.path().join("foo 2");

    let finished = just_created(&mut browser, workspace.path(), "foo", &created);
    drive(&mut browser, finished).await;

    assert_eq!(browser.renaming, Some(created));
    assert_eq!(browser.rename_input, "foo 2");
}

/// 等它列出来的时候在给别的改名：改到一半的名字不动，也不等改完了再抢。
#[tokio::test]
async fn a_rename_in_progress_is_not_taken_over_by_a_new_folder() {
    let workspace = tempfile::tempdir().unwrap();
    let report = workspace.path().join("report.txt");
    std::fs::write(&report, b"r").unwrap();
    let mut browser = browsing(workspace.path()).await;
    let created = workspace.path().join("foo");

    let finished = just_created(&mut browser, workspace.path(), "foo", &created);
    drop(browser.begin_rename(report.clone()));
    drop(browser.apply_rename_input_change("summary.txt".to_owned()));
    drive(&mut browser, finished).await;

    assert!(browser.entry_for_path(&created).is_some(), "列出来了");
    assert_eq!(browser.renaming, Some(report));
    assert_eq!(browser.rename_input, "summary.txt");
    assert!(browser.tab().awaited.is_none());
}

/// 一下建了几层，最里面那个不在眼前：不等着，不然以后走进去会突然改起名来。
#[tokio::test]
async fn a_folder_created_out_of_sight_is_not_renamed_later() {
    let workspace = tempfile::tempdir().unwrap();
    let mut browser = browsing(workspace.path()).await;
    let outer = workspace.path().join("outer");
    let leaf = outer.join("inner");

    let finished = just_created(&mut browser, workspace.path(), "outer/inner", &leaf);
    drive(&mut browser, finished).await;
    let entering = browser.navigate_to(outer, NavigationMode::RecordHistory);
    drive(&mut browser, entering).await;

    assert!(browser.entry_for_path(&leaf).is_some(), "走进去看得见");
    assert_eq!(browser.renaming, None);
}

/// 焦点所在的被移走了，让给下一个：这不是用户自己选的，做出来的照样等着选中。
#[test]
fn moving_the_focus_on_does_not_give_up_what_was_made() {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    let gone = PathBuf::from("/docs/original.png");
    browser.tab_mut().selected = Some(gone.clone());
    let made: Arc<[PathBuf]> = [PathBuf::from("/docs/converted.webp")].into();
    browser.tab_mut().awaited = Some(AwaitedEntries::Select(made));

    drop(browser.focus_after_removed_file_operation_paths(&[gone]));

    assert!(browser.tab().awaited.is_some());
}
