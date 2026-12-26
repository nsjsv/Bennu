//! clipboard.rs 的粘贴/删除/收纳测试。clipboard.rs 主体受 800 行预算
//! 约束,测试按本目录惯例拆成同级测试模块。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::clipboard::{move_paste_transfers, split_archive_member_sources};
use super::gather_sources_in_directory;
use crate::app::task_driving_tests::drive;
use crate::app::FileBrowser;
use crate::config;
use crate::model::{BrowserLocation, DirectoryCollectionPhase, Message};
use crate::model::{
    BrowserViewMode, DestructiveActionConfirmation, FileEntryContentModifier, LandingFolder,
    PendingOperation,
};
use crate::task::{Action, Task};
use crate::ui_request::UiRequest;
use desktop_linux::{NetworkConnection, NetworkConnectionId, NetworkMountState, NetworkProtocol};
use file_core::{DirectoryEntry, EntryMetadata, FileKind};
use file_operations::{
    CompletedTransfer, FileOperationCompletion, FileOperationHistoryEligibility,
    FileOperationOutcome,
};
use file_operations::{QueuedFileOperation, QueuedTransfer};

fn test_entry(path: &Path) -> DirectoryEntry {
    test_entry_with_kind(path, FileKind::File)
}

fn test_entry_with_kind(path: &Path, kind: FileKind) -> DirectoryEntry {
    DirectoryEntry::new(
        path.to_path_buf(),
        kind,
        EntryMetadata {
            len: 0,
            modified: None,
            ..EntryMetadata::default()
        },
        false,
    )
}

fn browser_with_entries(paths: &[PathBuf]) -> FileBrowser {
    let (mut browser, _) = FileBrowser::new(config::default_user_config());
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/workspace"));
    browser.tab_mut().entries = paths
        .iter()
        .map(|path| test_entry(path))
        .collect::<Vec<_>>()
        .into();
    browser
        .tab_mut()
        .selected_paths
        .replace(paths.iter().cloned().collect::<HashSet<_>>());
    browser.tab_mut().selected = paths.first().cloned();
    browser.tab_mut().directory_collection_phase = DirectoryCollectionPhase::Ready;
    browser
}

fn mount_network_connection(browser: &mut FileBrowser, mount_path: PathBuf) {
    let connection = NetworkConnection::new(
        NetworkConnectionId::new("nas"),
        "NAS",
        NetworkProtocol::Smb,
        "smb://server/share",
    )
    .unwrap();
    let id = connection.id.clone();
    browser.network_connections =
        crate::network_connections::NetworkConnectionState::from_connections(vec![connection]);
    browser
        .network_connections
        .accept_loaded(vec![(id, NetworkMountState::Mounted(mount_path))]);
}

/// 放进剪贴板，后台那一步当场做完。
fn on_clipboard(
    browser: &mut FileBrowser,
    put: impl FnOnce(&mut FileBrowser) -> crate::task::Task<crate::model::Message>,
) {
    drop(put(browser));
    browser
        .clipboard_batch
        .as_ref()
        .expect("放了一批")
        .prepare();
}

/// 复制出去的和粘贴读回来的都走窗口：放进剪贴板的几种格式，读回来还是同一批文件。
#[test]
fn copied_files_go_to_the_window_clipboard_and_paste_reads_them_back() {
    use futures::StreamExt;

    let file = PathBuf::from("/workspace/first.txt");
    let mut browser = browser_with_entries(std::slice::from_ref(&file));
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([file.clone()]));

    let copied = browser.move_selected().into_stream().expect("要放进剪贴板");
    let copied = futures::executor::block_on(copied.collect::<Vec<_>>());
    let batch = copied
        .into_iter()
        .find_map(|action| match action {
            Action::Request(UiRequest::CopyFiles(batch)) => Some(batch),
            _ => None,
        })
        .expect("没有交给窗口");

    let mut pasting = browser.paste_pending().into_stream().expect("要读剪贴板");
    let content = futures::executor::block_on(async {
        let Some(Action::Request(UiRequest::ReadDesktopClipboard(reply))) = pasting.next().await
        else {
            panic!("没有向窗口读");
        };
        let mime = desktop_linux::DESKTOP_CLIPBOARD_MIMES[0];
        let bytes = desktop_linux::file_clipboard_bytes(batch.selection(), mime);
        reply
            .send(Ok(Some((mime.to_owned(), bytes))))
            .expect("还在等");
        match pasting.next().await {
            Some(Action::Output(crate::model::Message::DesktopClipboardReadFinished {
                content,
                ..
            })) => content,
            _ => panic!("读到了没有交回状态机"),
        }
    });

    assert_eq!(
        content,
        Ok(Some(desktop_linux::DesktopClipboardContent::Files(
            desktop_linux::FileClipboardSelection::new(
                desktop_linux::FileClipboardOperation::Move,
                vec![file],
                desktop_linux::FileAccess::Own,
            )
        )))
    );
}

#[test]
fn new_clipboard_operation_replaces_cut_visual_membership() {
    let first = PathBuf::from("/workspace/first.txt");
    let second = PathBuf::from("/workspace/second.txt");
    let mut browser = browser_with_entries(&[first.clone(), second.clone()]);
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([first.clone()]));
    on_clipboard(&mut browser, FileBrowser::move_selected);
    assert_eq!(
        browser.file_entry_content_modifier(&first),
        FileEntryContentModifier::Cut
    );

    browser.tab_mut().selected = Some(second.clone());
    browser
        .tab_mut()
        .selected_paths
        .replace(HashSet::from([second.clone()]));
    on_clipboard(&mut browser, FileBrowser::move_selected);
    assert_eq!(
        browser.file_entry_content_modifier(&first),
        FileEntryContentModifier::None
    );
    assert_eq!(
        browser.file_entry_content_modifier(&second),
        FileEntryContentModifier::Cut
    );

    on_clipboard(&mut browser, FileBrowser::copy_selected);
    assert_eq!(
        browser.file_entry_content_modifier(&second),
        FileEntryContentModifier::Copied
    );
}

#[test]
fn move_paste_consumes_cut_visual_membership() {
    let source = PathBuf::from("/workspace/report.txt");
    let mut browser = browser_with_entries(std::slice::from_ref(&source));
    on_clipboard(&mut browser, FileBrowser::move_selected);
    assert_eq!(
        browser.file_entry_content_modifier(&source),
        FileEntryContentModifier::Cut
    );

    drop(browser.paste_operation(
        LandingFolder::own(PathBuf::from("/destination")),
        PendingOperation::Move(own_sources(vec![source.clone()])),
    ));
    assert!(browser.clipboard_batch.is_none());
    assert_eq!(
        browser.file_entry_content_modifier(&source),
        FileEntryContentModifier::None
    );
}

#[test]
fn move_paste_into_own_subtree_enqueues_nothing() {
    let project = PathBuf::from("/workspace/project");
    let mut browser = browser_with_entries(std::slice::from_ref(&project));

    // 与拖拽落地同一不变量:目录移入自身子树是空操作,直接跳过,
    // 不入队由传输引擎报错。
    drop(browser.paste_operation(
        LandingFolder::own(project.join("inner")),
        PendingOperation::Move(own_sources(vec![project.clone()])),
    ));
    assert!(browser.operation_queue.tasks().is_empty());
}

/// 复制了再粘贴回原来的文件夹：多一份副本，不问「替换吗」（要替换的就是它自己）。
#[tokio::test]
async fn pasting_into_the_folder_it_was_copied_from_makes_a_copy_without_asking() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path().canonicalize().unwrap();
    let report = folder.join("report.txt");
    std::fs::write(&report, "report").unwrap();
    let mut browser = browser_with_entries(std::slice::from_ref(&report));

    for _ in 0..2 {
        let pasted = browser.paste_operation(
            LandingFolder::own(folder.clone()),
            PendingOperation::Copy(own_sources(vec![report.clone()])),
        );
        crate::app::task_driving_tests::drive(&mut browser, pasted).await;
        assert!(browser.transfer_conflict.is_none());
    }

    for name in ["report.txt", "report copy.txt", "report copy 2.txt"] {
        let content = std::fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!(content, "report", "{name}");
    }
}

#[test]
fn move_paste_transfers_skips_no_op_sources_and_keeps_the_rest() {
    let already_there = PathBuf::from("/workspace/project");
    let outsider = PathBuf::from("/other/notes");

    // 混合选择:已在落点目录内的源是空操作,其余条目照常移动。
    let transfers =
        move_paste_transfers(Path::new("/workspace"), &[already_there, outsider.clone()]);

    assert_eq!(
        transfers,
        vec![QueuedTransfer::new(
            outsider,
            PathBuf::from("/workspace/notes")
        )]
    );
}

#[test]
fn local_delete_still_uses_trash_operation() {
    let local_path = PathBuf::from("/workspace/local.txt");
    let mut browser = browser_with_entries(std::slice::from_ref(&local_path));

    let command = browser.trash_selected();
    drop(command);

    assert!(browser.destructive_action_confirmation.is_none());
    assert_eq!(browser.operation_queue.tasks().len(), 1);
    assert!(matches!(
        &*browser.operation_queue.tasks()[0].operation,
        QueuedFileOperation::Trash { paths } if paths == &vec![local_path]
    ));
}

#[test]
fn network_delete_requests_permanent_delete_confirmation() {
    let mount_path = PathBuf::from("/run/user/1000/gvfs/smb-share:server=server,share=share");
    let network_path = mount_path.join("remote.txt");
    let mut browser = browser_with_entries(std::slice::from_ref(&network_path));
    mount_network_connection(&mut browser, mount_path);

    let command = browser.trash_selected();
    drop(command);

    assert_eq!(browser.operation_queue.tasks().len(), 0);
    assert!(matches!(
        &browser.destructive_action_confirmation,
        Some(DestructiveActionConfirmation::DeletePermanently { paths })
            if paths == &vec![network_path]
    ));
}

#[test]
fn mixed_local_and_network_delete_is_rejected() {
    let mount_path = PathBuf::from("/run/user/1000/gvfs/smb-share:server=server,share=share");
    let network_path = mount_path.join("remote.txt");
    let local_path = PathBuf::from("/workspace/local.txt");
    let mut browser = browser_with_entries(&[local_path, network_path]);
    mount_network_connection(&mut browser, mount_path);

    let command = browser.trash_selected();
    drop(command);

    assert_eq!(browser.operation_queue.tasks().len(), 0);
    assert!(browser.destructive_action_confirmation.is_none());
    assert_eq!(
        browser.current_error(),
        Some("Delete local and remote items separately so local files can use Trash")
    );
}

#[test]
fn columns_keyboard_paste_targets_focused_column_not_pointer_hover() {
    let project = PathBuf::from("/workspace/project");
    let mut browser = browser_with_entries(&[PathBuf::from("/workspace/a.txt")]);
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.tab_mut().deepest_open_column_directory = Some(project.clone());
    browser.focused_column_directory = Some(project.clone());
    browser.cursor_paste_directory = Some(PathBuf::from("/workspace"));

    assert_eq!(
        browser.paste_target().map(|target| target.directory),
        Some(project)
    );
}

#[test]
fn columns_keyboard_paste_falls_back_to_deepest_open_column_without_focus() {
    let project = PathBuf::from("/workspace/project");
    let mut browser = browser_with_entries(&[PathBuf::from("/workspace/a.txt")]);
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);
    browser.tab_mut().deepest_open_column_directory = Some(project.clone());
    browser.cursor_paste_directory = Some(PathBuf::from("/workspace"));

    assert_eq!(
        browser.paste_target().map(|target| target.directory),
        Some(project)
    );
}

#[test]
fn columns_keyboard_paste_falls_back_to_current_dir_when_nothing_open() {
    let mut browser = browser_with_entries(&[PathBuf::from("/workspace/a.txt")]);
    browser.tab_mut().choose_view_mode(BrowserViewMode::Columns);

    assert_eq!(
        browser.paste_target().map(|target| target.directory),
        Some(PathBuf::from("/workspace"))
    );
}

#[test]
fn duplicate_selected_enqueues_in_place_copies_for_whole_selection() {
    let report = PathBuf::from("/workspace/report.pdf");
    let notes = PathBuf::from("/workspace/notes");
    let mut browser = browser_with_entries(&[report.clone(), notes.clone()]);

    drop(browser.duplicate_selected());

    // 首选副本名 + KeepBoth：重名由复制引擎续编号，界面不查磁盘。
    let keep_both = |source: &PathBuf, target: &str| QueuedTransfer {
        conflict_strategy: file_core::TransferConflictStrategy::KeepBoth,
        ..QueuedTransfer::new(source.clone(), PathBuf::from(target))
    };
    assert_eq!(browser.operation_queue.tasks().len(), 1);
    assert!(matches!(
        &*browser.operation_queue.tasks()[0].operation,
        QueuedFileOperation::Duplicate { transfers, .. }
            if transfers == &vec![
                keep_both(&report, "/workspace/report copy.pdf"),
                keep_both(&notes, "/workspace/notes copy"),
            ]
    ));
}

/// `folder` 里的 `report.pdf`、`notes` 复制好了副本，做完那一刻：引擎给副本续了编号，列表还没列出来。
fn just_duplicated(folder: &Path) -> (FileBrowser, [PathBuf; 2], Task<Message>) {
    let sources = ["report.pdf", "notes"].map(|name| folder.join(name));
    let mut browser = browser_with_entries(&sources);
    browser.tab_mut().location = BrowserLocation::Directory(folder.to_path_buf());
    let copies = ["report copy 2.pdf", "notes copy 2"].map(|name| folder.join(name));
    for path in sources.iter().chain(&copies) {
        std::fs::write(path, b"same").unwrap();
    }
    let duplicate = QueuedFileOperation::Duplicate {
        transfers: vec![
            QueuedTransfer::new(sources[0].clone(), folder.join("report copy.pdf")),
            QueuedTransfer::new(sources[1].clone(), folder.join("notes copy")),
        ],
    };
    let task_id = browser.operation_queue.enqueue(duplicate);
    let transfers = sources.into_iter().zip(copies.clone());
    let finished = browser.accept_file_operation_finished(
        task_id,
        FileOperationCompletion::Succeeded(FileOperationOutcome::Copy {
            transfers: transfers
                .map(|(source, target)| CompletedTransfer { source, target })
                .collect(),
            left_behind: Vec::new(),
            history_eligibility: FileOperationHistoryEligibility::Replayable,
            metadata_loss: Default::default(),
        }),
    );
    (browser, copies, finished)
}

#[tokio::test]
async fn duplicate_completion_selects_the_copies_actually_created() {
    let workspace = tempfile::tempdir().unwrap();
    let (mut browser, copies, finished) = just_duplicated(workspace.path());

    drive(&mut browser, finished).await;

    assert_eq!(browser.tab().selected, Some(copies[1].clone()));
    assert_eq!(browser.tab().selected_paths, HashSet::from(copies));
}

/// 等重读的工夫用户点了别的：不把选中抢到副本上，接着按删除键删的是点的那个。
#[tokio::test]
async fn a_choice_made_while_copies_are_being_listed_is_kept() {
    let workspace = tempfile::tempdir().unwrap();
    let (mut browser, _, finished) = just_duplicated(workspace.path());
    let clicked = workspace.path().join("notes");

    browser.select_path(clicked.clone());
    drive(&mut browser, finished).await;

    assert_eq!(browser.tab().entries.len(), 4, "副本列出来了");
    assert_eq!(browser.operation_targets().paths(), [clicked]);
}

/// 副本还没做完就去了别的文件夹：做完时那里原来选着的照旧，不把焦点落到看不见的副本上，按删除键删的还是看得见的。
#[test]
fn copies_finished_after_leaving_the_folder_do_not_take_the_focus() {
    let kept = PathBuf::from("/elsewhere/kept.txt");
    let mut browser = browser_with_entries(std::slice::from_ref(&kept));
    browser.tab_mut().location = BrowserLocation::Directory(PathBuf::from("/elsewhere"));

    let results = vec![PathBuf::from("/workspace/big copy.iso")];
    drop(browser.select_results(results.into()));

    assert_eq!(browser.operation_targets().paths(), [kept]);
}

/// 焦点停在列表里没有的一项上（别处留下来的）：删除、复制都当什么也没选。
#[test]
fn a_focus_that_is_not_listed_is_not_worked_on() {
    let mut browser = browser_with_entries(&[PathBuf::from("/workspace/a.txt")]);
    browser.tab_mut().clear_selection();
    browser.tab_mut().selected = Some(PathBuf::from("/workspace/gone.txt"));

    assert!(browser.operation_targets().is_empty());
    assert!(!browser.has_active_file_selection());
    assert_eq!(browser.trash_selected().units(), 0);
}

#[test]
fn gather_sources_keeps_only_entries_inside_the_target_directory() {
    let in_current = PathBuf::from("/workspace/report.txt");
    let in_other_column = PathBuf::from("/workspace/project/plan.txt");

    let sources = gather_sources_in_directory(
        &[in_current.clone(), in_other_column],
        &PathBuf::from("/workspace"),
    );

    assert_eq!(sources, vec![in_current]);
}

#[test]
fn new_folder_from_selection_enqueues_one_undoable_move_batch() {
    let workspace = tempfile::tempdir().unwrap();
    let report = workspace.path().join("report.txt");
    let mut browser = browser_with_entries(std::slice::from_ref(&report));
    browser.tab_mut().location = BrowserLocation::Directory(workspace.path().to_path_buf());

    drop(browser.new_folder_from_selection());

    assert_eq!(browser.operation_queue.tasks().len(), 1);
    assert!(matches!(
        &*browser.operation_queue.tasks()[0].operation,
        QueuedFileOperation::GatherSelectionIntoNewFolder { directory, sources }
            if directory == &workspace.path().join("New Folder")
                && sources == &vec![report.clone()]
    ));
}

#[test]
fn archive_file_itself_is_a_real_source_not_an_archive_member() {
    let directory = tempfile::tempdir().unwrap();
    // 归档边界只需真实存在的归档文件,成员按路径形态判定,无需真实解包。
    let archive = directory.path().join("docs.zip");
    std::fs::write(&archive, b"payload").unwrap();
    let member = archive.join("photos/1.txt");
    let plain = directory.path().join("notes.txt");
    std::fs::write(&plain, b"data").unwrap();

    // 粘贴与拖放共用这一拆分:zip 本体搬的是包本身,只有包内成员走提取。
    let (members, real) =
        split_archive_member_sources(vec![archive.clone(), member.clone(), plain.clone()]);

    assert_eq!(members, vec![member]);
    assert_eq!(real, vec![archive, plain]);
}

#[test]
fn the_trash_has_no_paste_target() {
    let mut browser = browser_with_entries(&[PathBuf::from("/workspace/a.txt")]);
    browser.tab_mut().location = BrowserLocation::Trash;

    assert_eq!(browser.paste_target().map(|target| target.directory), None);
}

fn own_sources(paths: Vec<PathBuf>) -> crate::model::TransferSources {
    crate::model::TransferSources {
        paths,
        access: desktop_linux::FileAccess::Own,
    }
}
