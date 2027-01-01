use std::sync::atomic::AtomicUsize;

use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use super::*;

const EXT4_SUPER_MAGIC: u64 = 0xef53;
const VFAT_SUPER_MAGIC: u64 = 0x4d44;

fn facts(device: u64, kind: u64) -> FilesystemFacts {
    FilesystemFacts {
        device,
        kind,
        block_size: 4096,
        available_bytes: Some(1 << 30),
    }
}

/// 空洞也写满的盘。
fn whole(block_size: u64) -> Footprint {
    Footprint {
        block_size,
        skips_holes: false,
    }
}

fn controls() -> FileOperationControls {
    FileOperationControls::running(CancellationToken::new())
}

/// 一个目录：两个文件（1 字节、5000 字节）、一个链接、一个空子目录。
fn tallied(
    root: &Path,
    footprint: Footprint,
    controls: &FileOperationControls,
    scanned: &AtomicUsize,
) -> Result<(TransferTally, u64), TallyError> {
    let metadata = std::fs::symlink_metadata(root).unwrap();
    tally_tree(root, &metadata, footprint, controls, scanned)
}

fn folder(root: &Path) -> PathBuf {
    let folder = root.join("folder");
    std::fs::create_dir_all(folder.join("empty")).unwrap();
    std::fs::write(folder.join("a"), b"a").unwrap();
    std::fs::write(folder.join("b"), vec![0; 5000]).unwrap();
    std::os::unix::fs::symlink("a", folder.join("link")).unwrap();
    folder
}

#[test]
fn a_tree_counts_files_and_links_and_whole_blocks() {
    let directory = tempdir().unwrap();
    let folder = folder(directory.path());
    let scanned = AtomicUsize::new(0);

    let Ok((tally, allocated)) = tallied(&folder, whole(32 * 1024), &controls(), &scanned) else {
        panic!("the folder is readable");
    };

    assert_eq!(
        tally,
        TransferTally {
            files: 3,
            bytes: 5001
        }
    );
    // 两个目录各一块，两个文件各一簇（32 KiB），链接不占。
    assert_eq!(allocated, 4 * 32 * 1024);
    assert_eq!(scanned.load(Ordering::Relaxed), 4);
}

#[test]
fn an_empty_folder_still_counts_as_one_item() {
    let directory = tempdir().unwrap();
    let scanned = AtomicUsize::new(0);
    let Ok((tally, _)) = tallied(directory.path(), whole(4096), &controls(), &scanned) else {
        panic!("readable");
    };
    assert_eq!(tally, TransferTally { files: 1, bytes: 0 });
}

/// 虚拟机的硬盘写过 1 MiB、看着 1 TiB：放到认得空洞的盘上只要 1 MiB，不能说放不下；U 盘（exFAT）上要整份写。
#[test]
fn a_file_with_holes_needs_only_what_was_written_where_holes_stay() {
    let directory = tempdir().unwrap();
    let disk = directory.path().join("disk.img");
    let file = std::fs::File::create(&disk).unwrap();
    std::os::unix::fs::FileExt::write_all_at(&file, &[1; 1 << 20], 5 << 30).unwrap();
    file.set_len(1 << 40).unwrap();
    let needed = |target| {
        let footprint = Footprint::between(Some(facts(1, EXT4_SUPER_MAGIC)), Some(target));
        let Ok((tally, allocated)) = tallied(&disk, footprint, &controls(), &AtomicUsize::new(0))
        else {
            panic!("readable");
        };
        assert_eq!(tally.bytes, 1 << 40, "进度还是照看着的长度数");
        allocated
    };
    assert!(needed(facts(2, EXT4_SUPER_MAGIC)) < 2 << 20);
    assert_eq!(needed(facts(2, VFAT_SUPER_MAGIC)), 1 << 40);
}

#[test]
fn space_is_only_needed_where_data_is_really_written() {
    let other_disk = facts(2, VFAT_SUPER_MAGIC);
    for (operation, source, target, needed) in [
        (
            TransferOperation::Copy,
            facts(1, EXT4_SUPER_MAGIC),
            other_disk,
            true,
        ),
        (
            TransferOperation::Move,
            facts(1, EXT4_SUPER_MAGIC),
            other_disk,
            true,
        ),
        (
            TransferOperation::Move,
            facts(1, EXT4_SUPER_MAGIC),
            facts(1, EXT4_SUPER_MAGIC),
            false,
        ),
        (
            TransferOperation::Copy,
            facts(1, EXT4_SUPER_MAGIC),
            facts(1, EXT4_SUPER_MAGIC),
            true,
        ),
        (
            TransferOperation::Copy,
            facts(1, BTRFS_SUPER_MAGIC),
            facts(1, BTRFS_SUPER_MAGIC),
            false,
        ),
        (
            TransferOperation::Copy,
            facts(1, BTRFS_SUPER_MAGIC),
            facts(3, BTRFS_SUPER_MAGIC),
            false,
        ),
    ] {
        assert_eq!(
            required_bytes(100, operation, source, target) == 100,
            needed,
            "{operation:?} {source:?} -> {target:?}"
        );
    }
}

#[tokio::test]
async fn a_skipped_item_whose_target_exists_needs_no_space_and_unreadable_items_are_unknown() {
    let directory = tempdir().unwrap();
    let folder = folder(directory.path());
    let target = directory.path().join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::create_dir(target.join("folder")).unwrap();
    let requests = [
        TransferRequest {
            source: folder.clone(),
            target: target.join("folder"),
            operation: TransferOperation::Copy,
            conflict_strategy: TransferConflictStrategy::Skip,
        },
        TransferRequest {
            source: directory.path().join("missing"),
            target: target.join("missing"),
            operation: TransferOperation::Copy,
            conflict_strategy: TransferConflictStrategy::Fail,
        },
    ];

    let survey = TransferSurvey::scan(&requests, &controls(), &AtomicUsize::new(0))
        .await
        .unwrap();

    assert_eq!(
        survey.tally(0),
        Some(TransferTally {
            files: 3,
            bytes: 5001
        })
    );
    assert!(survey.demands.is_empty());
    assert_eq!(survey.tally(1), None);
    assert_eq!(survey.space_shortage().await, None);
}

#[tokio::test]
async fn a_canceled_survey_stops() {
    let directory = tempdir().unwrap();
    let folder = folder(directory.path());
    let cancel = CancellationToken::new();
    cancel.cancel();
    let requests = [TransferRequest {
        source: folder,
        target: directory.path().join("copy"),
        operation: TransferOperation::Copy,
        conflict_strategy: TransferConflictStrategy::Fail,
    }];

    let survey = TransferSurvey::scan(
        &requests,
        &FileOperationControls::running(cancel),
        &AtomicUsize::new(0),
    )
    .await;

    assert!(matches!(survey, Err(FileError::Cancelled)));
}
