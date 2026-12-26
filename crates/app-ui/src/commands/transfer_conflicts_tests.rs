use std::path::Path;

use super::*;

/// read_dir 顺序不稳定,按集合比较子项传输。
fn contains_transfer(transfers: &[QueuedTransfer], source: &Path, target: &Path) -> bool {
    transfers
        .iter()
        .any(|transfer| transfer.source == source && transfer.target == target)
}

#[tokio::test]
async fn merge_expansion_transfers_children_without_new_conflicts() {
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("source");
    let target = workspace.path().join("target");
    std::fs::create_dir_all(source.join("nested")).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(source.join("report.txt"), b"report").unwrap();
    std::fs::write(source.join("nested").join("child.txt"), b"child").unwrap();

    let (transfers, conflicts) = expand_transfer_conflict_merges(
        vec![(source.clone(), target.clone())],
        Vec::new(),
        Vec::new(),
    )
    .await
    .unwrap();

    // 目标目录为空:子项全部照原名落位,不产生新冲突。
    assert!(conflicts.is_empty());
    assert_eq!(transfers.len(), 2);
    assert!(contains_transfer(
        &transfers,
        &source.join("report.txt"),
        &target.join("report.txt")
    ));
    assert!(contains_transfer(
        &transfers,
        &source.join("nested"),
        &target.join("nested")
    ));
}

#[tokio::test]
async fn merge_expansion_reflags_same_named_children_as_new_conflicts() {
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("source");
    let target = workspace.path().join("target");
    std::fs::create_dir_all(source.join("nested")).unwrap();
    std::fs::create_dir_all(target.join("nested")).unwrap();
    std::fs::write(source.join("nested").join("inner.txt"), b"inner").unwrap();
    std::fs::write(source.join("dup.txt"), b"source content").unwrap();
    std::fs::write(target.join("dup.txt"), b"target content").unwrap();

    let (transfers, conflicts) = expand_transfer_conflict_merges(
        vec![(source.clone(), target.clone())],
        Vec::new(),
        Vec::new(),
    )
    .await
    .unwrap();

    assert_eq!(transfers.len(), 2);
    // 嵌套同名目录再次进冲突清单且仍可合并,逐层推进;
    // 同名文件不可合并,留在对话框里按替换/保留两者裁决。
    let nested_conflict = conflicts
        .iter()
        .find(|conflict| conflict.source == source.join("nested"))
        .unwrap();
    assert_eq!(nested_conflict.target, target.join("nested"));
    assert!(nested_conflict.can_merge());
    let file_conflict = conflicts
        .iter()
        .find(|conflict| conflict.source == source.join("dup.txt"))
        .unwrap();
    assert!(!file_conflict.can_merge());
    assert_eq!(
        file_conflict.source_metadata.len,
        "source content".len() as u64
    );
}

#[tokio::test]
async fn merged_children_are_asked_by_name_before_the_remaining_conflicts() {
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("source");
    let target = workspace.path().join("target");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    // 建的顺序和名字顺序相反：tmpfs 读出来就是倒着的。
    for name in ["第10集.txt", "第2集.txt", "b.txt", "a.txt"] {
        std::fs::write(source.join(name), b"source").unwrap();
        std::fs::write(target.join(name), b"target").unwrap();
    }
    let remaining = TransferConflictItem {
        source: workspace.path().join("other/z.txt"),
        target: workspace.path().join("elsewhere/z.txt"),
        source_metadata: file_core::TransferConflictMetadata {
            is_directory: false,
            len: 1,
            modified: None,
        },
        target_metadata: file_core::TransferConflictMetadata {
            is_directory: false,
            len: 1,
            modified: None,
        },
    };

    let (_, conflicts) = expand_transfer_conflict_merges(
        vec![(source.clone(), target.clone())],
        Vec::new(),
        vec![remaining.clone()],
    )
    .await
    .unwrap();

    let asked = conflicts
        .iter()
        .map(|conflict| conflict.source.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        asked,
        [
            source.join("a.txt"),
            source.join("b.txt"),
            source.join("第2集.txt"),
            source.join("第10集.txt"),
            remaining.source,
        ]
    );
}

#[tokio::test]
async fn only_transfers_without_a_decided_strategy_are_checked_for_conflicts() {
    let workspace = tempfile::tempdir().unwrap();
    let source = workspace.path().join("report.pdf");
    let taken = workspace.path().join("report副本.pdf");
    std::fs::write(&source, b"report").unwrap();
    std::fs::write(&taken, b"older copy").unwrap();
    let undecided = QueuedTransfer::new(source.clone(), taken.clone());
    // 原位副本带着 KeepBoth 入场：重名时怎么办已经定了，不该再问。
    let keep_both = QueuedTransfer {
        conflict_strategy: TransferConflictStrategy::KeepBoth,
        ..QueuedTransfer::new(source, taken)
    };

    let decided = own_conflicts(&[keep_both]).await.unwrap();
    let asked = own_conflicts(&[undecided]).await.unwrap();
    assert_eq!(decided.len(), 0);
    assert_eq!(asked.len(), 1);
}
