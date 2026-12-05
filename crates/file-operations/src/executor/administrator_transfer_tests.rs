//! 树怎么走、冲突怎么办和身份无关：两头都按自己的身份经 GIO 跑本机临时目录（用不着 GVfs 和
//! 授权），以管理员身份的那一头由虚拟机里的 `desktop-linux/tests/admin_files_gvfs.rs` 试。

use std::fs;
use std::path::Path;

use file_core::FileOperationControls;
use tokio_util::sync::CancellationToken;

use super::*;

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

async fn transfer(
    kind: AdministratorTransferKind,
    transfers: Vec<QueuedTransfer>,
) -> Result<FileOperationOutcome, String> {
    let (events, mut received) = tokio::sync::mpsc::channel(64);
    let drain = tokio::spawn(async move { while received.recv().await.is_some() {} });
    let outcome = run_administrator_transfer(
        kind,
        transfers,
        TransferAccess::OWN,
        FileOperationControls::running(CancellationToken::new()),
        1,
        &events,
    )
    .await;
    drop(events);
    drain.await.unwrap();
    outcome
}

fn with(source: &Path, target: &Path, strategy: TransferConflictStrategy) -> QueuedTransfer {
    QueuedTransfer {
        source: source.to_path_buf(),
        target: target.to_path_buf(),
        conflict_strategy: strategy,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_tree_is_copied_with_its_links() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("src");
    write(&source.join("a.txt"), "a");
    write(&source.join("deep/b.txt"), "b");
    std::os::unix::fs::symlink("a.txt", source.join("link")).unwrap();
    let target = temp.path().join("out/src");
    fs::create_dir(temp.path().join("out")).unwrap();

    transfer(
        AdministratorTransferKind::Copy,
        vec![QueuedTransfer::new(source.clone(), target.clone())],
    )
    .await
    .unwrap();

    assert_eq!(read(&target.join("a.txt")), "a");
    assert_eq!(read(&target.join("deep/b.txt")), "b");
    assert_eq!(
        fs::read_link(target.join("link")).unwrap(),
        Path::new("a.txt")
    );
    assert_eq!(read(&source.join("a.txt")), "a", "the source stays");
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_to_conflicts_are_followed() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("new.txt");
    write(&source, "new");
    let taken = temp.path().join("out/new.txt");
    write(&taken, "old");

    // 没定答案的冲突不覆盖。
    let refused = transfer(
        AdministratorTransferKind::Copy,
        vec![QueuedTransfer::new(source.clone(), taken.clone())],
    )
    .await;
    assert!(refused.is_err());
    assert_eq!(read(&taken), "old");

    transfer(
        AdministratorTransferKind::Copy,
        vec![with(&source, &taken, TransferConflictStrategy::Skip)],
    )
    .await
    .unwrap();
    assert_eq!(read(&taken), "old");

    transfer(
        AdministratorTransferKind::Copy,
        vec![with(&source, &taken, TransferConflictStrategy::KeepBoth)],
    )
    .await
    .unwrap();
    assert_eq!(read(&taken), "old");
    let kept = fs::read_dir(temp.path().join("out"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| *path != taken)
        .collect::<Vec<_>>();
    assert_eq!(kept.len(), 1);
    assert_eq!(read(&kept[0]), "new");

    transfer(
        AdministratorTransferKind::Copy,
        vec![with(&source, &taken, TransferConflictStrategy::Replace)],
    )
    .await
    .unwrap();
    assert_eq!(read(&taken), "new");
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_into_a_merged_folder_leaves_what_was_skipped_behind() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("photos");
    write(&source.join("fresh.jpg"), "fresh");
    write(&source.join("clash.jpg"), "source copy");
    write(&source.join("inner/fresh.jpg"), "inner");
    let target = temp.path().join("out/photos");
    write(&target.join("clash.jpg"), "target copy");

    transfer(
        AdministratorTransferKind::Move,
        vec![with(&source, &target, TransferConflictStrategy::Merge)],
    )
    .await
    .unwrap();

    assert_eq!(read(&target.join("fresh.jpg")), "fresh");
    assert_eq!(read(&target.join("inner/fresh.jpg")), "inner");
    assert_eq!(read(&target.join("clash.jpg")), "target copy");
    // 没搬过去的留在原处，装着它的文件夹也留着；搬过去的不在了。
    assert_eq!(read(&source.join("clash.jpg")), "source copy");
    assert!(!source.join("fresh.jpg").exists());
    assert!(!source.join("inner").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merging_move_keeps_everything_inside_a_skipped_folder() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("project");
    write(&source.join("docs/a.txt"), "a");
    write(&source.join("docs/deep/b.txt"), "b");
    write(&source.join("fresh.txt"), "fresh");
    let target = temp.path().join("out/project");
    // 目标里同名的 docs 是文件：文件夹对文件合并不了，整个 docs 跳过。
    write(&target.join("docs"), "a file");

    transfer(
        AdministratorTransferKind::Move,
        vec![with(&source, &target, TransferConflictStrategy::Merge)],
    )
    .await
    .unwrap();

    assert_eq!(read(&target.join("fresh.txt")), "fresh");
    assert_eq!(read(&target.join("docs")), "a file");
    assert_eq!(read(&source.join("docs/a.txt")), "a");
    assert_eq!(read(&source.join("docs/deep/b.txt")), "b");
    assert!(!source.join("fresh.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_on_one_disk_is_a_rename() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("folder");
    write(&source.join("a.txt"), "a");
    let target = temp.path().join("moved");

    transfer(
        AdministratorTransferKind::Move,
        vec![QueuedTransfer::new(source.clone(), target.clone())],
    )
    .await
    .unwrap();

    assert!(!source.exists());
    assert_eq!(read(&target.join("a.txt")), "a");
}
