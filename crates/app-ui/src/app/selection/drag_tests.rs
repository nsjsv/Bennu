//! drag.rs 的拖拽生命周期/意图/落地测试。drag.rs 主体受 800 行预算
//! 约束,测试按本目录惯例(activation_tests 等)拆成同级测试模块。

use std::path::PathBuf;

use bennu_ui_types::keyboard;

use super::drag::{safe_file_drop_target};
use crate::model::{
    FileDragDropIntent, FileDropTarget,
};
use crate::sidebar_devices::SidebarDeviceEntry;
use desktop_linux::{StorageDeviceAccess, StorageDeviceId};
use file_operations::QueuedFileOperation;

#[test]
fn drag_drop_intent_follows_live_modifiers() {
    let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
    let target = PathBuf::from("/tmp/drag-target");

    // 无修饰=移动意图(现状)。
    assert_eq!(
        browser.file_drag_drop_intent(&[], &target),
        FileDragDropIntent::Move
    );

    browser.keyboard_modifiers = keyboard::Modifiers::CTRL;
    assert_eq!(
        browser.file_drag_drop_intent(&[], &target),
        FileDragDropIntent::Copy
    );

    // Shift 与 Ctrl+Shift 都保持移动语义:Shift 本身就是移动修饰键。
    browser.keyboard_modifiers = keyboard::Modifiers::SHIFT;
    assert_eq!(
        browser.file_drag_drop_intent(&[], &target),
        FileDragDropIntent::Move
    );
    browser.keyboard_modifiers = keyboard::Modifiers::CTRL | keyboard::Modifiers::SHIFT;
    assert_eq!(
        browser.file_drag_drop_intent(&[], &target),
        FileDragDropIntent::Move
    );

    // Alt=创建链接;Ctrl 与 Alt 同时按住时 Ctrl 复制优先。
    browser.keyboard_modifiers = keyboard::Modifiers::ALT;
    assert_eq!(
        browser.file_drag_drop_intent(&[], &target),
        FileDragDropIntent::CreateLink
    );
    browser.keyboard_modifiers = keyboard::Modifiers::CTRL | keyboard::Modifiers::ALT;
    assert_eq!(
        browser.file_drag_drop_intent(&[], &target),
        FileDragDropIntent::Copy
    );
}

#[test]
fn alt_drag_intent_falls_back_to_move_on_remote_mount() {
    let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
    browser.sidebar_devices.devices = vec![SidebarDeviceEntry {
        id: StorageDeviceId::new("gvfs"),
        uuid: None,
        label: "gvfs".to_owned(),
        detail: None,
        size_bytes: 0,
        mount_points: vec![PathBuf::from("/run/user/1000/gvfs")],
        access: StorageDeviceAccess::RemoteFilesystem,
        locked: false,
        can_mount: true,
        can_unmount: true,
        removal: None,
    }];
    browser.keyboard_modifiers = keyboard::Modifiers::ALT;

    let remote_source = PathBuf::from("/run/user/1000/gvfs/mtp/DCIM/photo.jpg");
    let local_source = PathBuf::from("/home/user/photo.jpg");
    let local_target = PathBuf::from("/home/user/photos");
    let remote_target = PathBuf::from("/run/user/1000/gvfs/mtp/DCIM");

    // 源或落点在远程挂载:gvfs 上 symlink 不可靠,回退移动。
    assert_eq!(
        browser.file_drag_drop_intent(&[remote_source], &local_target),
        FileDragDropIntent::Move
    );
    assert_eq!(
        browser.file_drag_drop_intent(std::slice::from_ref(&local_source), &remote_target),
        FileDragDropIntent::Move
    );
    assert_eq!(
        browser.file_drag_drop_intent(std::slice::from_ref(&local_source), &local_target),
        FileDragDropIntent::CreateLink
    );
}

#[test]
fn move_drag_with_fully_no_op_batch_does_nothing() {
    let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("project");
    std::fs::create_dir(&folder).unwrap();

    // 全部都是空操作(目录移入自身):不入队任何传输。
    drop(browser.move_dragged_files(vec![folder.clone()], folder.clone()));
    assert!(browser.operation_queue.tasks().is_empty());
}

#[test]
fn alt_drag_release_queues_symlinks_into_target_directory() {
    let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("report.pdf");
    std::fs::write(&source, b"data").unwrap();
    let target = directory.path().join("archive");
    std::fs::create_dir(&target).unwrap();

    browser.keyboard_modifiers = keyboard::Modifiers::ALT;
    drop(browser.move_dragged_files(vec![source.clone()], target.clone()));

    assert_eq!(browser.operation_queue.tasks().len(), 1);
    match &*browser.operation_queue.tasks()[0].operation {
        QueuedFileOperation::CreateSymbolicLinks { links } => {
            assert_eq!(links.len(), 1);
            assert_eq!(links[0].target_path, source);
            assert_eq!(links[0].link_path, target.join("report link.pdf"));
        }
        other => panic!("expected symlink creation, got {other:?}"),
    }
}

#[test]
fn ctrl_drag_inside_same_directory_plans_in_place_duplicate() {
    let (browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("report.pdf");
    std::fs::write(&source, b"data").unwrap();
    // 首选副本名已被占用：界面不查磁盘，照样给首选名，由复制引擎按 KeepBoth 续编号。
    std::fs::write(directory.path().join("report copy.pdf"), b"older copy").unwrap();

    let transfer = browser.duplicate_transfer(&source, directory.path());

    assert_eq!(transfer.target, directory.path().join("report copy.pdf"));
    assert_eq!(
        transfer.conflict_strategy,
        file_core::TransferConflictStrategy::KeepBoth
    );
}

#[test]
fn unsafe_directory_targets_are_rejected_for_every_source_relationship() {
    let file_source = PathBuf::from("/workspace/report.txt");
    let directory_source = PathBuf::from("/workspace/project");

    for (sources, target) in [
        (vec![file_source.clone()], PathBuf::from("/workspace")),
        (vec![directory_source.clone()], directory_source.clone()),
        (
            vec![directory_source.clone()],
            directory_source.join("nested"),
        ),
    ] {
        assert!(
            safe_file_drop_target(&sources, Some(FileDropTarget::Directory(target)),).is_none()
        );
    }
}

#[test]
fn expanded_subdirectory_source_can_move_back_to_tab_root() {
    let source = PathBuf::from("/workspace/root/expanded/report.txt");
    let root = PathBuf::from("/workspace/root");

    assert_eq!(
        safe_file_drop_target(
            std::slice::from_ref(&source),
            Some(FileDropTarget::Directory(root.clone())),
        ),
        Some(FileDropTarget::Directory(root))
    );
}

#[test]
fn move_drag_of_archive_members_extracts_into_target_directory() {
    let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
    let directory = tempfile::tempdir().unwrap();
    // 虚拟包内路径只要求归档边界是真实存在的归档文件,成员条目按
    // 路径形态判定,无需真实解包。
    let archive = directory.path().join("docs.zip");
    std::fs::write(&archive, b"payload").unwrap();
    let member = archive.join("photos/1.txt");
    let destination = directory.path().join("landing");
    std::fs::create_dir(&destination).unwrap();

    drop(browser.move_dragged_files(vec![member.clone()], destination.clone()));

    assert_eq!(browser.operation_queue.tasks().len(), 1);
    assert!(matches!(
        &*browser.operation_queue.tasks()[0].operation,
        QueuedFileOperation::ExtractArchiveMembers { sources, destination: target, password: None }
            if sources == &vec![member.clone()] && target == &destination
    ));
}

#[test]
fn mixed_drag_extracts_members_alongside_real_file_transfers() {
    let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("docs.zip");
    std::fs::write(&archive, b"payload").unwrap();
    let member = archive.join("photos/1.txt");
    let real_file = directory.path().join("notes.txt");
    std::fs::write(&real_file, b"data").unwrap();
    let destination = directory.path().join("landing");
    std::fs::create_dir(&destination).unwrap();

    drop(browser.move_dragged_files(vec![member.clone(), real_file], destination.clone()));

    // 包内成员进了提取队列而不是真实传输队列(后者会对虚拟路径
    // symlink_metadata 报 os error 20);真实文件照常走冲突检查管线,
    // 不在此断言。混合多选时两路并行,提取已在任务表里。
    assert_eq!(browser.operation_queue.tasks().len(), 1);
    assert!(matches!(
        &*browser.operation_queue.tasks()[0].operation,
        QueuedFileOperation::ExtractArchiveMembers { sources, .. } if sources == &vec![member]
    ));
}

#[test]
fn ctrl_drag_of_archive_members_extracts_into_target_directory() {
    let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("docs.zip");
    std::fs::write(&archive, b"payload").unwrap();
    let member = archive.join("report.pdf");
    let destination = directory.path().join("landing");
    std::fs::create_dir(&destination).unwrap();
    browser.keyboard_modifiers = keyboard::Modifiers::CTRL;

    drop(browser.move_dragged_files(vec![member], destination));

    // Ctrl 复制意图与移动同样分流:包内成员复制不出,降级为提取。
    assert_eq!(browser.operation_queue.tasks().len(), 1);
    assert!(matches!(
        &*browser.operation_queue.tasks()[0].operation,
        QueuedFileOperation::ExtractArchiveMembers { .. }
    ));
}

#[test]
fn drag_landing_inside_archive_does_nothing() {
    let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("docs.zip");
    std::fs::write(&archive, b"payload").unwrap();
    let real_file = directory.path().join("notes.txt");
    std::fs::write(&real_file, b"data").unwrap();
    let inside_archive = archive.join("photos");

    // 落点在包内:与粘贴的包内只读门控同源,移动意图不执行。
    drop(browser.move_dragged_files(vec![real_file.clone()], inside_archive));
    assert!(browser.operation_queue.tasks().is_empty());

    // 包根(归档文件本身视作目录的浏览入口)同样是包内落点,
    // 复制意图同样被吞掉。
    browser.keyboard_modifiers = keyboard::Modifiers::CTRL;
    drop(browser.move_dragged_files(vec![real_file], archive));
    assert!(browser.operation_queue.tasks().is_empty());
}

#[test]
fn alt_drag_with_archive_members_queues_nothing() {
    let (mut browser, _) = crate::app::FileBrowser::new(crate::config::default_user_config());
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("docs.zip");
    std::fs::write(&archive, b"payload").unwrap();
    let member = archive.join("report.pdf");
    let real_file = directory.path().join("notes.txt");
    std::fs::write(&real_file, b"data").unwrap();
    let target = directory.path().join("landing");
    std::fs::create_dir(&target).unwrap();
    browser.keyboard_modifiers = keyboard::Modifiers::ALT;

    // 建链意图遇包内成员整批不做:不为虚拟路径创建悬空符号链接,
    // 也不悄悄退化成对剩余真实文件的移动(意图中途变卦更误导)。
    drop(browser.move_dragged_files(vec![real_file, member], target));
    assert!(browser.operation_queue.tasks().is_empty());
}

