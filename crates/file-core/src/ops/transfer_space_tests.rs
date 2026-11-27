use std::path::PathBuf;

use super::*;
use crate::ops::recoverable_transfer::{FileIdentity, SourceManifestEntry};

const EXT4_SUPER_MAGIC: u64 = 0xef53;
const VFAT_SUPER_MAGIC: u64 = 0x4d44;

fn facts(device: u64, kind: u64, block_size: u64) -> FilesystemFacts {
    FilesystemFacts {
        device,
        kind,
        block_size,
        available_bytes: Some(1 << 30),
    }
}

fn entry(name: &str, object_kind: FileObjectKind, size: u64) -> SourceManifestEntry {
    SourceManifestEntry {
        relative_path: PathBuf::from(name),
        identity: FileIdentity {
            device: 1,
            inode: 1,
            object_kind,
            size,
            modified_seconds: 0,
            modified_nanoseconds: 0,
            changed_seconds: 0,
            changed_nanoseconds: 0,
            symbolic_link_target: None,
        },
    }
}

/// 一个目录，里面两个文件（1 字节、5000 字节）和一个链接。
fn folder() -> SourceManifest {
    SourceManifest {
        root: PathBuf::from("/src/folder"),
        entries: vec![
            entry("", FileObjectKind::Directory, 0),
            entry("a", FileObjectKind::RegularFile, 1),
            entry("b", FileObjectKind::RegularFile, 5000),
            entry("link", FileObjectKind::SymbolicLink, 0),
        ],
    }
}

#[test]
fn copying_to_another_disk_counts_every_file_and_folder_in_whole_blocks() {
    let required = required_bytes(
        &folder(),
        RecoverableTransferOperation::Copy,
        facts(1, EXT4_SUPER_MAGIC, 4096),
        facts(2, VFAT_SUPER_MAGIC, 32 * 1024),
    );

    // 目录一块，1 字节的文件一块，5000 字节的文件也是一块（簇 32 KiB），链接不占块。
    assert_eq!(required, 3 * 32 * 1024);
}

#[test]
fn moving_within_one_disk_is_a_rename_and_takes_no_space() {
    let disk = facts(1, EXT4_SUPER_MAGIC, 4096);

    assert_eq!(
        required_bytes(&folder(), RecoverableTransferOperation::Move, disk, disk),
        0
    );
    assert!(
        required_bytes(&folder(), RecoverableTransferOperation::Copy, disk, disk) > 0,
        "copying within ext4 writes the data again"
    );
}

#[test]
fn moving_to_another_disk_writes_the_data() {
    assert!(
        required_bytes(
            &folder(),
            RecoverableTransferOperation::Move,
            facts(1, EXT4_SUPER_MAGIC, 4096),
            facts(2, EXT4_SUPER_MAGIC, 4096),
        ) > 0
    );
}

#[test]
fn copies_that_clone_are_not_counted() {
    let btrfs = facts(1, BTRFS_SUPER_MAGIC, 4096);
    let xfs = facts(3, XFS_SUPER_MAGIC, 4096);

    assert_eq!(
        required_bytes(&folder(), RecoverableTransferOperation::Copy, btrfs, btrfs),
        0
    );
    assert_eq!(
        required_bytes(&folder(), RecoverableTransferOperation::Copy, xfs, xfs),
        0
    );
    // 两个 btrfs 设备号：可能是同一个盘的两个子卷，复制照样走克隆，拿不准就不算。
    assert_eq!(
        required_bytes(
            &folder(),
            RecoverableTransferOperation::Copy,
            btrfs,
            facts(2, BTRFS_SUPER_MAGIC, 4096),
        ),
        0
    );
    // 从 btrfs 拷到 U 盘照样要写。
    assert!(
        required_bytes(
            &folder(),
            RecoverableTransferOperation::Copy,
            btrfs,
            facts(4, VFAT_SUPER_MAGIC, 4096),
        ) > 0
    );
}

#[tokio::test]
async fn a_real_copy_that_does_not_fit_on_a_real_disk_is_reported() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("folder");
    let target = temp.path().join("target");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&target).unwrap();
    let disk = FilesystemFacts::read(&target).unwrap();
    let Some(available) = disk.available_bytes else {
        return;
    };
    let huge = SourceManifest {
        root: source.clone(),
        entries: vec![entry(
            "big",
            FileObjectKind::RegularFile,
            available + (1 << 30),
        )],
    };
    let record = |manifest: SourceManifest, operation| TransferJournalRecord {
        task_id: 1,
        key: crate::TransferWorkKey::top_level(0),
        request: crate::RecoverableTransferRequest {
            source: source.clone(),
            requested_target: target.join("folder"),
            operation,
            conflict_strategy: TransferConflictStrategy::Fail,
            verification: crate::FileOperationVerification::default(),
        },
        checkpoint: TransferCheckpoint::AwaitingManifest,
        revision: 0,
        manifest: Some(manifest),
        replacement_manifest: None,
    };

    // 同一个盘：移动是改名，放得下；复制要看文件系统能不能克隆。
    assert_eq!(
        transfer_space_shortage(&[record(huge.clone(), RecoverableTransferOperation::Move)]).await,
        None
    );
    let copy =
        transfer_space_shortage(&[record(huge.clone(), RecoverableTransferOperation::Copy)]).await;
    if disk.clones_copies() {
        assert_eq!(copy, None);
    } else {
        let shortage = copy.expect("does not fit");
        assert_eq!(shortage.destination, target);
        assert!(shortage.required_bytes > shortage.available_bytes);
    }

    // 重启后接着做、已经开了头的记录：剩多少说不准，不拦。
    let mut started = record(huge, RecoverableTransferOperation::Copy);
    started.checkpoint = TransferCheckpoint::CancelIntent(Box::new(started.checkpoint.clone()));
    assert_eq!(transfer_space_shortage(&[started]).await, None);
}
