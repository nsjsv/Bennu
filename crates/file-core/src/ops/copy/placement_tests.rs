use std::os::unix::fs::{symlink, PermissionsExt};
use std::sync::Arc;

use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use super::super::swapping::{backup_path, not_swapped, put_back};
use super::*;
use crate::ops::copy::{
    copy_path_with_options, move_path_with_options, FileTransferOptions, MovedSources,
    WrittenFilesystems,
};

fn options(conflict_strategy: TransferConflictStrategy) -> FileTransferOptions {
    FileTransferOptions::running(CancellationToken::new()).with_conflict_strategy(conflict_strategy)
}

async fn remove_source(
    moved: MovedSources,
    controls: &FileOperationControls,
) -> Result<(), FileError> {
    let mut removed = MovedSources::remove_all(vec![moved], controls).await?;
    removed.pop().unwrap()
}

/// 移动一项，等写到盘上，再删源。
async fn move_whole(
    from: &Path,
    to: &Path,
    conflict_strategy: TransferConflictStrategy,
) -> Result<CopiedTarget, StoppedTransfer> {
    let mut controls = FileOperationControls::running(CancellationToken::new());
    let written = Arc::new(WrittenFilesystems::default());
    let moved = MovedSources::new(written.clone());
    let placed = move_path_with_options(from, to, options(conflict_strategy), &moved).await;
    written.flush(&mut controls).await?;
    remove_source(moved, &controls).await?;
    placed
}

fn names(directory: &Path) -> Vec<String> {
    let mut names = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    names.sort();
    names
}

#[tokio::test]
async fn a_copied_tree_leaves_no_part_files() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    std::fs::create_dir_all(source.join("nested")).unwrap();
    std::fs::write(source.join("a.txt"), b"a").unwrap();
    std::fs::write(source.join("nested/b.txt"), b"b").unwrap();
    let target = directory.path().join("copy");

    let copied = copy_path_with_options(&source, &target, options(TransferConflictStrategy::Fail))
        .await
        .unwrap();

    assert_eq!(copied.target.as_deref(), Some(target.as_path()));
    assert_eq!(names(&target), ["a.txt", "nested"]);
    assert_eq!(names(&target.join("nested")), ["b.txt"]);
    assert_eq!(std::fs::read(target.join("nested/b.txt")).unwrap(), b"b");
}

/// 写好的 `.part` 改名时正式名被别人占了：报冲突（说的是源和正式名），别人的留着。`publish` 自己不删
/// `.part`，放这一项的地方失败时才删。
#[tokio::test]
async fn a_part_file_whose_name_was_taken_meanwhile_stays() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source.txt");
    let part = directory.path().join(".file.txt.part");
    let taken = directory.path().join("file.txt");
    std::fs::write(&part, b"new").unwrap();
    std::fs::write(&taken, b"theirs").unwrap();

    let error = publish(
        &source,
        &part,
        taken.clone(),
        EntryNameKind::File,
        TransferConflictStrategy::Fail,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        FileError::Copy { ref from, ref to, ref source }
            if source.kind() == io::ErrorKind::AlreadyExists
                && from.ends_with("source.txt")
                && *to == taken
    ));
    assert_eq!(std::fs::read(&part).unwrap(), b"new");
    assert_eq!(std::fs::read(&taken).unwrap(), b"theirs");

    let kept_both = publish(
        &source,
        &part,
        taken.clone(),
        EntryNameKind::File,
        TransferConflictStrategy::KeepBoth,
    )
    .await
    .unwrap();
    assert_eq!(kept_both, directory.path().join("file 2.txt"));
    assert_eq!(std::fs::read(kept_both).unwrap(), b"new");
}

/// 写 `.part` 失败：错误说的是源和正式名，不出现 `.part`。
#[tokio::test]
async fn a_failed_write_names_the_target_not_its_part_file() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("report.txt");
    std::fs::write(&source, b"report").unwrap();
    // 目标所在的“文件夹”其实是个文件：`.part` 建不出来（root 也一样）。
    std::fs::write(directory.path().join("blocker"), b"").unwrap();
    let target = directory.path().join("blocker/report.txt");
    let source_object = inspect_transfer_source(&source).await.unwrap();
    let mut controls = FileOperationControls::running(CancellationToken::new());

    let error = write_part(
        &source,
        &target,
        &source_object,
        &mut Placement {
            controls: &mut controls,
            progress: None,
            strategy_engine: None,
            source_after: SourceAfterPlacement::Keep,
        },
    )
    .await
    .unwrap_err();

    assert!(
        matches!(error, FileError::Copy { ref from, ref to, .. } if *from == source && *to == target),
        "{error:?}"
    );
    assert!(!error.to_string().contains(".part"), "{error}");
}

/// 替换牵涉目录时整棵新内容先放在 `.名字.part`：里面出错报到正式位置。
#[test]
fn errors_inside_a_staged_tree_name_the_final_place() {
    let staged = Path::new("/target/.photos.part");
    let final_path = Path::new("/target/photos");

    let copy = reported_at_final_name(
        copy_error(
            Path::new("/source/photos/day1/a.jpg"),
            Path::new("/target/.photos.part/day1/a.jpg"),
            io::Error::other("disk full"),
        ),
        staged,
        final_path,
    );
    assert!(matches!(
        copy,
        FileError::Copy { ref from, ref to, .. }
            if from == Path::new("/source/photos/day1/a.jpg")
                && to == Path::new("/target/photos/day1/a.jpg")
    ));

    let times = reported_at_final_name(
        FileError::PreserveTimes {
            path: staged.to_path_buf(),
            source: io::Error::other("read-only"),
        },
        staged,
        final_path,
    );
    assert!(matches!(times, FileError::PreserveTimes { ref path, .. } if path == final_path));

    // 不在暂存位置下的路径不动（源那一头、别的目录）。
    let elsewhere = reported_at_final_name(
        FileError::Metadata {
            path: PathBuf::from("/target/photos.part.old"),
            source: io::Error::other("gone"),
        },
        staged,
        final_path,
    );
    assert!(matches!(
        elsewhere,
        FileError::Metadata { ref path, .. } if path == Path::new("/target/photos.part.old")
    ));
}

/// 取消、失败时这次自己建的 `.part` 删掉，不留着占盘（2026-12-19 用户定），正式名也不出现。取消在拷内容时
/// 到还是拷完、改名之前到都一样：已经取消的操作里两处都会停。
#[tokio::test]
async fn a_canceled_copy_removes_its_part_file() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("big.bin");
    std::fs::write(&source, vec![7; 4 << 20]).unwrap();
    let target = directory.path().join("copy.bin");
    let cancel = CancellationToken::new();
    cancel.cancel();
    let source_object = inspect_transfer_source(&source).await.unwrap();
    let mut controls = FileOperationControls::running(cancel);

    let written = write_part(
        &source,
        &target,
        &source_object,
        &mut Placement {
            controls: &mut controls,
            progress: None,
            strategy_engine: None,
            source_after: SourceAfterPlacement::Keep,
        },
    )
    .await;

    assert!(matches!(written, Err(FileError::Cancelled)), "{written:?}");
    assert_eq!(names(directory.path()), ["big.bin"]);
}

#[tokio::test]
async fn replacing_swaps_in_the_new_item_and_leaves_nothing_behind() {
    for (source_is_directory, target_is_directory) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        let directory = tempdir().unwrap();
        let source = directory.path().join("source");
        let target = directory.path().join("target");
        let make = |path: &Path, is_directory: bool, content: &[u8]| {
            if is_directory {
                std::fs::create_dir(path).unwrap();
                std::fs::write(path.join("inside"), content).unwrap();
            } else {
                std::fs::write(path, content).unwrap();
            }
        };
        make(&source, source_is_directory, b"new");
        make(&target, target_is_directory, b"old");

        copy_path_with_options(&source, &target, options(TransferConflictStrategy::Replace))
            .await
            .unwrap();

        let content = if source_is_directory {
            std::fs::read(target.join("inside")).unwrap()
        } else {
            std::fs::read(&target).unwrap()
        };
        assert_eq!(content, b"new");
        assert_eq!(names(directory.path()), ["source", "target"]);
    }
}

/// 替换时新内容没写完就失败：旧目标一点不动，写了一半的新内容删掉；别人的、上次留下的 `.part` 不碰。
#[tokio::test]
async fn a_failed_replacement_leaves_the_old_target_alone() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    std::fs::create_dir_all(source.join("locked")).unwrap();
    std::fs::write(source.join("locked/secret"), b"x").unwrap();
    std::fs::set_permissions(
        source.join("locked"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let target = directory.path().join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("old"), b"old").unwrap();
    let leftover = directory.path().join(".target.part");
    std::fs::create_dir(&leftover).unwrap();
    std::fs::write(leftover.join("kept"), b"kept").unwrap();

    let copied =
        copy_path_with_options(&source, &target, options(TransferConflictStrategy::Replace)).await;
    std::fs::set_permissions(
        source.join("locked"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    assert!(copied.unwrap_err().unfinished.is_none());
    assert_eq!(names(&target), ["old"]);
    assert_eq!(names(&leftover), ["kept"]);
    assert_eq!(
        names(directory.path()),
        [".target.part", "source", "target"]
    );
}

/// 换到一半有人又占了那个名字：旧的挪不回去，用户得知道它在哪。
#[tokio::test]
async fn an_old_item_that_cannot_go_back_is_reported_where_it_is() {
    let root = tempdir().unwrap();
    let album = root.path().join("album");
    let backup = backup_path(&album);
    std::fs::create_dir(&backup).unwrap();
    std::fs::write(&album, b"someone else").unwrap();

    let error = not_swapped(FileError::Cancelled, put_back(&backup, &album).await);

    let FileError::EntryMovesIncomplete { unrestored, .. } = error else {
        panic!("unexpected error: {error:?}");
    };
    assert_eq!(unrestored[0].original, album);
    assert_eq!(unrestored[0].current, backup);
    assert!(backup.is_dir());
    assert_eq!(std::fs::read(&album).unwrap(), b"someone else");
}

#[tokio::test]
async fn moving_on_one_filesystem_renames_and_never_replaces() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a"), b"a").unwrap();
    let target = directory.path().join("moved");

    move_whole(&source, &target, TransferConflictStrategy::Fail)
        .await
        .unwrap();
    assert!(!source.exists());
    assert_eq!(std::fs::read(target.join("a")).unwrap(), b"a");

    let other = directory.path().join("other");
    std::fs::write(&other, b"other").unwrap();
    assert!(move_whole(&other, &target, TransferConflictStrategy::Fail)
        .await
        .is_err());
    let kept = move_whole(&other, &target, TransferConflictStrategy::KeepBoth)
        .await
        .unwrap();
    assert_eq!(kept.target, Some(directory.path().join("moved 2")));
    assert_eq!(std::fs::read(target.join("a")).unwrap(), b"a");
}

/// 合并移动：子项移进已有目录；撞名的文件留在源里，源目录因此也留着。
#[tokio::test]
async fn a_merging_move_keeps_conflicting_files_in_the_source() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    let target = directory.path().join("target");
    std::fs::create_dir_all(source.join("sub")).unwrap();
    std::fs::create_dir_all(target.join("sub")).unwrap();
    std::fs::write(source.join("new"), b"new").unwrap();
    std::fs::write(source.join("sub/clash"), b"mine").unwrap();
    std::fs::write(target.join("sub/clash"), b"theirs").unwrap();

    move_whole(&source, &target, TransferConflictStrategy::Merge)
        .await
        .unwrap();

    assert_eq!(std::fs::read(target.join("new")).unwrap(), b"new");
    assert_eq!(std::fs::read(target.join("sub/clash")).unwrap(), b"theirs");
    assert_eq!(std::fs::read(source.join("sub/clash")).unwrap(), b"mine");
    assert!(!source.join("new").exists());
}

/// 跨盘移动删源之前核对：源在复制期间被改了就留着它。
#[tokio::test]
async fn a_source_changed_while_moving_is_kept() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    std::fs::write(&source, b"before").unwrap();
    let source_object = inspect_transfer_source(&source).await.unwrap();
    let moved = MovedSources::new(Arc::default());
    SourceAfterPlacement::RemoveLater(&moved).item_placed(
        &source,
        &directory.path().join("target"),
        &source_object,
    );
    std::fs::write(&source, b"after, longer").unwrap();

    let controls = FileOperationControls::running(CancellationToken::new());
    let removed = remove_source(moved, &controls).await;

    assert!(matches!(removed, Err(FileError::Move { .. })));
    assert_eq!(std::fs::read(&source).unwrap(), b"after, longer");
}

/// 和 `here` 不在同一个文件系统上的临时目录；沙盒里找不到第二个文件系统时没有，用到它的测试跳过。
fn other_filesystem(here: &Path) -> Option<tempfile::TempDir> {
    use std::os::unix::fs::MetadataExt;
    let elsewhere = tempfile::tempdir_in("/dev/shm").ok()?;
    let device = |path: &Path| std::fs::metadata(path).unwrap().dev();
    (device(here) != device(elsewhere.path())).then_some(elsewhere)
}

/// 跨文件系统移动：目标在另一个文件系统上时复制过去再删源。
#[tokio::test]
async fn moving_across_filesystems_copies_then_removes_the_source() {
    let here = tempdir().unwrap();
    let Some(elsewhere) = other_filesystem(here.path()) else {
        return;
    };
    let source = here.path().join("folder");
    std::fs::create_dir_all(source.join("sub")).unwrap();
    std::fs::write(source.join("sub/file"), b"data").unwrap();
    let target = elsewhere.path().join("folder");

    move_whole(&source, &target, TransferConflictStrategy::Fail)
        .await
        .unwrap();

    assert!(!source.exists());
    assert_eq!(std::fs::read(target.join("sub/file")).unwrap(), b"data");
    assert_eq!(names(&target.join("sub")), ["file"]);
}

/// 删源的时候不管看到哪一刻，源文件夹要么一个不少、要么整个不见了：停在任何一刻都不会剩下半个看着正常的源，让人
/// 照样再移动一次、拿半个的换掉那边完整的。
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_moved_across_filesystems_is_never_seen_half_deleted() {
    const FILES: usize = 3000;
    let here = tempdir().unwrap();
    let Some(elsewhere) = other_filesystem(here.path()) else {
        return;
    };
    let source = here.path().join("folder");
    std::fs::create_dir(&source).unwrap();
    for index in 0..FILES {
        std::fs::write(source.join(index.to_string()), b"x").unwrap();
    }
    let watched = source.clone();
    let watching = std::thread::spawn(move || {
        while let Ok(entries) = std::fs::read_dir(&watched) {
            let count = entries.count();
            // 数的时候它还在原来的名字下面，数出来的才算。
            if count != FILES && watched.exists() {
                return Some(count);
            }
        }
        None
    });
    let target = elsewhere.path().join("folder");

    move_whole(&source, &target, TransferConflictStrategy::Fail)
        .await
        .unwrap();

    assert_eq!(watching.join().unwrap(), None, "看到了半个源文件夹");
    assert_eq!(names(&target).len(), FILES);
    assert_eq!(names(here.path()), [""; 0], "隐藏名下面的也删了");
}

/// 移动期间源里新出现的文件不跟着没了：还在原来的文件夹里、原来的名字下面。
#[tokio::test]
async fn a_file_that_appears_while_its_folder_is_moved_stays_where_it_was_put() {
    let here = tempdir().unwrap();
    let source = here.path().join("folder");
    std::fs::create_dir(&source).unwrap();
    let old = source.join("old");
    std::fs::write(&old, b"old").unwrap();
    let old_object = inspect_transfer_source(&old).await.unwrap();
    let moved = MovedSources::new(Default::default());
    let inside = moved.staged();
    let placed = SourceAfterPlacement::RemoveLater(&inside);
    placed.item_placed(&old, Path::new("/elsewhere/folder/old"), &old_object);
    placed.directory_placed(&source);
    moved.tree_placed(&source, inside);
    std::fs::write(source.join("new"), b"new").unwrap();

    let controls = FileOperationControls::running(CancellationToken::new());
    remove_source(moved, &controls).await.unwrap();

    assert_eq!(names(here.path()), ["folder"]);
    assert_eq!(names(&source), ["new"]);
}

/// 跨盘移动替换一个文件夹：新内容换到正式名字之后才删源，源一样不剩。
#[tokio::test]
async fn a_replacing_move_across_filesystems_removes_the_source_after_the_swap() {
    let here = tempdir().unwrap();
    let Some(elsewhere) = other_filesystem(here.path()) else {
        return;
    };
    let source = here.path().join("folder");
    std::fs::create_dir_all(source.join("sub")).unwrap();
    std::fs::write(source.join("a"), b"new a").unwrap();
    std::fs::write(source.join("sub/b"), b"new b").unwrap();
    let target = elsewhere.path().join("folder");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("old"), b"old").unwrap();

    move_whole(&source, &target, TransferConflictStrategy::Replace)
        .await
        .unwrap();

    assert!(!source.exists());
    assert_eq!(names(&target), ["a", "sub"]);
    assert_eq!(std::fs::read(target.join("sub/b")).unwrap(), b"new b");
    assert_eq!(names(elsewhere.path()), ["folder"]);
}

/// 跨盘移动替换一个文件夹，放进 `.part` 放到一半出错：源一样不少，旧目标不动，放了一半的删掉。
#[tokio::test]
async fn a_replacing_move_that_fails_before_the_swap_keeps_the_whole_source() {
    let here = tempdir().unwrap();
    let Some(elsewhere) = other_filesystem(here.path()) else {
        return;
    };
    let source = here.path().join("folder");
    // 一个一个放时根下的文件先放好，子文件夹里的东西后放：读不了的文件夹放到一半才出错。
    std::fs::create_dir_all(source.join("sub/locked")).unwrap();
    std::fs::write(source.join("a"), b"new a").unwrap();
    std::fs::set_permissions(
        source.join("sub/locked"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let target = elsewhere.path().join("folder");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("old"), b"old").unwrap();

    let moved = move_whole(&source, &target, TransferConflictStrategy::Replace).await;
    std::fs::set_permissions(
        source.join("sub/locked"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    assert!(moved.is_err());
    assert_eq!(std::fs::read(source.join("a")).unwrap(), b"new a");
    assert!(source.join("sub/locked").is_dir());
    assert_eq!(names(&target), ["old"]);
    assert_eq!(names(elsewhere.path()), ["folder"]);
}

/// 同一目录的子项同时放：树完整、目录时间照样在所有后代放完之后才补；
/// 一个子项出错时其余已经放好的留着，报那个错。
#[tokio::test]
async fn children_placed_side_by_side_finish_the_tree() {
    use std::os::unix::fs::MetadataExt;
    let directory = tempdir().unwrap();
    let source = directory.path().join("source");
    for folder in ["a", "b"] {
        std::fs::create_dir_all(source.join(folder)).unwrap();
        for index in 0..40 {
            std::fs::write(source.join(folder).join(format!("{index}")), [index as u8]).unwrap();
        }
    }
    let old = filetime::FileTime::from_unix_time(1_000_000, 0);
    filetime::set_file_mtime(source.join("a"), old).unwrap();
    let target = directory.path().join("copy");
    let engine = std::sync::Arc::new(TransferStrategyEngine::probe(
        std::fs::metadata(directory.path()).unwrap().dev(),
        directory.path(),
    ));
    let parallel = || options(TransferConflictStrategy::Fail).with_strategy_engine(engine.clone());

    copy_path_with_options(&source, &target, parallel())
        .await
        .unwrap();

    for folder in ["a", "b"] {
        assert_eq!(names(&target.join(folder)).len(), 40);
    }
    assert_eq!(std::fs::read(target.join("b/7")).unwrap(), [7]);
    assert_eq!(
        std::fs::metadata(target.join("a")).unwrap().mtime(),
        1_000_000
    );

    // 读不了的那个报错；同时在放的照样放完，正式名下的都是完整内容。
    std::fs::set_permissions(source.join("b/3"), std::fs::Permissions::from_mode(0o000)).unwrap();
    let again = directory.path().join("again");
    let failed = copy_path_with_options(&source.join("b"), &again, parallel()).await;
    std::fs::set_permissions(source.join("b/3"), std::fs::Permissions::from_mode(0o644)).unwrap();
    // 放了一半的那个文件夹报出去，调用方好收走。
    assert_eq!(failed.unwrap_err().unfinished.as_ref(), Some(&again));
    for name in names(&again) {
        if let Some(index) = name
            .strip_prefix('.')
            .and_then(|name| name.strip_suffix(".part"))
        {
            assert_eq!(index, "3");
            continue;
        }
        let index: u8 = name.parse().unwrap();
        assert_eq!(std::fs::read(again.join(&name)).unwrap(), [index]);
    }
}

/// 上次没写完留下的 `.part` 不碰：这次写到下一个空名，写完照常改成正式名。
#[tokio::test]
async fn a_leftover_part_file_is_left_alone() {
    let directory = tempdir().unwrap();
    let source = directory.path().join("file.txt");
    std::fs::write(&source, b"new").unwrap();
    let target = directory.path().join("copy.txt");
    std::fs::write(directory.path().join(".copy.txt.part"), b"half").unwrap();

    copy_path_with_options(&source, &target, options(TransferConflictStrategy::Fail))
        .await
        .unwrap();

    assert_eq!(std::fs::read(&target).unwrap(), b"new");
    assert_eq!(
        std::fs::read(directory.path().join(".copy.txt.part")).unwrap(),
        b"half"
    );
    assert_eq!(
        names(directory.path()),
        [".copy.txt.part", "copy.txt", "file.txt"]
    );
}

/// 链接替换掉它自己指着的东西，内容就没了：拒绝，两边都不动。经另一个链接绕过去的、指到要替换的文件夹里面的也一样。
#[tokio::test]
async fn a_link_never_replaces_what_it_points_to() {
    let directory = tempdir().unwrap();
    let photos = directory.path().join("pictures/photos");
    let desk = directory.path().join("desk");
    std::fs::create_dir_all(photos.join("2024")).unwrap();
    std::fs::create_dir(&desk).unwrap();
    std::fs::write(photos.join("2024/a.jpg"), b"a").unwrap();
    let report = directory.path().join("pictures/report.txt");
    std::fs::write(&report, b"important").unwrap();

    symlink(&photos, desk.join("photos")).unwrap();
    symlink(desk.join("photos/2024"), desk.join("nested")).unwrap();
    symlink("../pictures/report.txt", desk.join("report.txt")).unwrap();
    symlink(desk.join("report.txt"), desk.join("again")).unwrap();
    for (link, target) in [
        ("photos", &photos),
        ("nested", &photos),
        ("report.txt", &report),
        ("again", &report),
    ] {
        let link = desk.join(link);
        let copied =
            copy_path_with_options(&link, target, options(TransferConflictStrategy::Replace)).await;
        let moved = move_whole(&link, target, TransferConflictStrategy::Replace).await;
        for refused in [copied, moved] {
            assert!(
                matches!(
                    refused,
                    Err(StoppedTransfer {
                        error: FileError::InvalidInput { .. },
                        unfinished: None
                    })
                ),
                "{link:?}: {refused:?}"
            );
        }
        assert!(link.is_symlink());
    }
    assert_eq!(std::fs::read(photos.join("2024/a.jpg")).unwrap(), b"a");
    assert_eq!(std::fs::read(&report).unwrap(), b"important");

    // 指着别处的、断了的照常替换。
    symlink("nowhere", desk.join("broken")).unwrap();
    for (link, target) in [("photos", &report), ("broken", &photos)] {
        move_whole(&desk.join(link), target, TransferConflictStrategy::Replace)
            .await
            .unwrap();
        assert!(target.is_symlink());
    }
}

/// 源里同一个文件的两个名字（硬链接）：删了一个，另一个的变更时间跟着变，不能当成被人改过。
#[tokio::test]
async fn hard_linked_files_are_all_moved_across_filesystems() {
    let here = tempdir().unwrap();
    let Some(elsewhere) = other_filesystem(here.path()) else {
        return;
    };
    let source = here.path().join("folder");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a"), b"same").unwrap();
    std::fs::hard_link(source.join("a"), source.join("b")).unwrap();
    let target = elsewhere.path().join("folder");

    move_whole(&source, &target, TransferConflictStrategy::Fail)
        .await
        .unwrap();

    assert!(!source.exists());
    assert_eq!(names(&target), ["a", "b"]);
}

/// 源里有一个删不掉：别的照样删，报那一个；已经换上去的一样不少。
#[tokio::test]
async fn one_source_that_cannot_be_removed_does_not_keep_the_others() {
    let here = tempdir().unwrap();
    let Some(elsewhere) = other_filesystem(here.path()) else {
        return;
    };
    let source = here.path().join("folder");
    std::fs::create_dir_all(source.join("locked")).unwrap();
    std::fs::write(source.join("a"), b"a").unwrap();
    std::fs::write(source.join("locked/b"), b"b").unwrap();
    let read_only = std::fs::Permissions::from_mode(0o555);
    std::fs::set_permissions(source.join("locked"), read_only).unwrap();
    let target = elsewhere.path().join("folder");
    std::fs::create_dir(&target).unwrap();

    let moved = move_whole(&source, &target, TransferConflictStrategy::Replace).await;
    for folder in [&source, &target] {
        let writable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(folder.join("locked"), writable).unwrap();
    }

    let error = moved.unwrap_err().error;
    assert!(matches!(error, FileError::Delete { path, .. } if path.ends_with("locked/b")));
    assert_eq!(names(&source), ["locked"]);
    assert_eq!(names(&target), ["a", "locked"]);
    assert_eq!(std::fs::read(target.join("locked/b")).unwrap(), b"b");
}

/// 名字已经顶到文件系统上限的也复制得了：写的时候用的临时名、换下来的备份名、编号都剪得下。
#[tokio::test]
async fn a_file_with_the_longest_name_is_copied_and_replaced() {
    let directory = tempdir().unwrap();
    let name = format!("{}.txt", "字".repeat(83));
    let source = directory.path().join(&name);
    std::fs::write(&source, b"new").unwrap();
    let inner = directory.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    let target = inner.join(&name);

    for strategy in [
        TransferConflictStrategy::Fail,
        TransferConflictStrategy::Replace,
        TransferConflictStrategy::KeepBoth,
    ] {
        copy_path_with_options(&source, &target, options(strategy))
            .await
            .unwrap();
    }

    assert_eq!(std::fs::read(&target).unwrap(), b"new");
    let copies = names(&inner);
    assert_eq!(copies.len(), 2, "{copies:?}");
    assert!(copies.iter().any(|copy| copy.ends_with("字 2.txt")));
}
