//! 正往盘上放、正从盘上读的时候盘被拔掉：源一个不少，任务很快报错收尾，不会一直挂着。
//!
//! 要一块能真拔的 USB 盘（虚拟机里由外面拔；在系统里删掉设备不算，内核会先把没写的写完），默认不跑，一次只跑一个：
//! `FILE_MANAGER_REMOVABLE_DISK=<盘上的空文件夹> FILE_MANAGER_UNPLUG=<把它拔掉的程序>
//! FILE_MANAGER_REPLUG=<重新插上、挂回原处的程序> cargo test -p file-operations --test unplugged_disk <名字>
//! -- --ignored`。

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use file_core::{
    move_path_with_options, FileOperationControls, FileTransferOptions, MovedSources,
    WrittenFilesystems,
};
use file_operations::{
    run_file_operation, FileOperationCompletion, FileOperationEvent, FileOperationProgressUpdate,
    FileOperationQueue, QueuedFileOperation, QueuedTransfer,
};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

mod disk_fixture;
use disk_fixture::{assert_whole, listed, noise, replacing};

const FILES: usize = 60;
const EACH: usize = 4 * 1024 * 1024;
/// 拔掉以后最多等这么久：内核给盘的命令超时是 30 秒，拔掉的盘不用等它。
const PATIENCE: Duration = Duration::from_secs(20);

fn removable_disk() -> PathBuf {
    std::env::var_os("FILE_MANAGER_REMOVABLE_DISK")
        .expect("FILE_MANAGER_REMOVABLE_DISK")
        .into()
}

fn run_program_in(variable: &str) {
    let program = std::env::var_os(variable).unwrap_or_else(|| panic!("{variable}"));
    assert!(Command::new(program).status().unwrap().success());
}

/// 一相册照片，放在自己的盘上。
fn album_on(folder: &std::path::Path) -> PathBuf {
    let album = folder.join("album");
    fs::create_dir(&album).unwrap();
    for index in 0..FILES {
        fs::write(album.join(format!("{index:03}.jpg")), noise(EACH)).unwrap();
    }
    album
}

/// 等到 `moment` 说的那件事就把盘拔掉，再等任务收尾。
async fn run_and_unplug(
    operation: QueuedFileOperation,
    moment: impl Fn(&FileOperationEvent) -> bool,
) -> FileOperationCompletion {
    let mut queue = FileOperationQueue::new();
    queue.enqueue(operation);
    let running = queue.poll_driver_launch().unwrap();
    let (events, mut received) = tokio::sync::mpsc::channel(64);
    let run = tokio::spawn(run_file_operation(running, events));
    let mut unplugged = false;
    let finish = async {
        while let Some(event) = received.recv().await {
            if !unplugged && moment(&event) {
                unplugged = true;
                run_program_in("FILE_MANAGER_UNPLUG");
            }
        }
        run.await.unwrap()
    };
    let completion = tokio::time::timeout(PATIENCE, finish)
        .await
        .expect("盘拔了任务还挂着");
    assert!(unplugged, "还没拔就做完了：{completion:?}");
    eprintln!("{completion:?}");
    completion
}

fn is_copying(event: &FileOperationEvent) -> bool {
    matches!(
        event,
        FileOperationEvent::Progressed {
            update: FileOperationProgressUpdate::Transfer { bytes: Some(_), .. },
            ..
        }
    )
}

async fn a_move_keeps_every_source(
    replaces_old: bool,
    moment: impl Fn(&FileOperationEvent) -> bool,
) {
    let own = TempDir::new().unwrap();
    let source = album_on(own.path());
    let before = listed(&source);
    let target = removable_disk().join("album");
    let transfer = if replaces_old {
        fs::create_dir(&target).unwrap();
        fs::write(target.join("old.txt"), b"old").unwrap();
        replacing(source.clone(), target)
    } else {
        QueuedTransfer::new(source.clone(), target)
    };
    let transfers = vec![transfer];
    let completion = run_and_unplug(QueuedFileOperation::Move { transfers }, moment).await;
    // 拔得晚了一点、已经写完的可以算成功：那插回来以后，盘上每个文件都要是完整的。
    if let FileOperationCompletion::Succeeded(_) = completion {
        run_program_in("FILE_MANAGER_REPLUG");
        let target = removable_disk().join("album");
        assert_eq!(listed(&target), before);
        assert_whole(&target, &before, &noise(EACH));
    } else {
        assert_eq!(listed(&source), before);
        assert_whole(&source, &before, &noise(EACH));
    }
}

#[tokio::test]
#[ignore = "requires FILE_MANAGER_REMOVABLE_DISK that FILE_MANAGER_UNPLUG pulls out"]
async fn unplugging_halfway_through_a_move_keeps_every_source() {
    a_move_keeps_every_source(false, is_copying).await;
}

#[tokio::test]
#[ignore = "requires FILE_MANAGER_REMOVABLE_DISK that FILE_MANAGER_UNPLUG pulls out"]
async fn unplugging_halfway_through_a_replacing_move_keeps_every_source() {
    a_move_keeps_every_source(true, is_copying).await;
}

/// 字节都拷过去了、还没真写到盘上的那一段：这时最容易以为已经好了。
#[tokio::test]
#[ignore = "requires FILE_MANAGER_REMOVABLE_DISK that FILE_MANAGER_UNPLUG pulls out"]
async fn unplugging_while_a_move_is_written_out_keeps_every_source() {
    a_move_keeps_every_source(false, |event| {
        matches!(event, FileOperationEvent::Flushing { .. })
    })
    .await;
}

/// 从盘上往外拷、往外搬：到手的都是完整的，没有半截的。
#[tokio::test]
#[ignore = "requires FILE_MANAGER_REMOVABLE_DISK that FILE_MANAGER_UNPLUG pulls out"]
async fn unplugging_the_source_leaves_only_whole_files() {
    let source = album_on(&removable_disk());
    // 不清掉的话全在内存里，拔了也读得到。
    for name in listed(&source) {
        let file = fs::File::open(source.join(name)).unwrap();
        file.sync_all().unwrap();
        // SAFETY: 描述符在这一句里开着；只是请内核丢掉这个文件的页缓存。
        let dropped = unsafe {
            use std::os::fd::AsRawFd;
            libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED)
        };
        assert_eq!(dropped, 0);
    }
    let own = TempDir::new().unwrap();
    let target = own.path().join("album");
    let transfers = vec![QueuedTransfer::new(source, target.clone())];
    let completion = run_and_unplug(QueuedFileOperation::Move { transfers }, is_copying).await;
    assert!(
        matches!(completion, FileOperationCompletion::Failed { .. }),
        "{completion:?}"
    );
    let arrived = listed(&target);
    assert!(arrived.len() < FILES, "拔之前就全读完了");
    assert_whole(&target, &arrived, &noise(EACH));
}

/// 都拷到内存里了、还没开始刷盘，盘就已经没了：刷盘不能说刷好了，不然接着就删源。
#[tokio::test]
#[ignore = "requires FILE_MANAGER_REMOVABLE_DISK that FILE_MANAGER_UNPLUG pulls out"]
async fn a_disk_gone_before_the_flush_is_not_flushed() {
    let own = TempDir::new().unwrap();
    let with_files = album_on(own.path());
    // 没有内容要写的也一样：文件夹、空文件只在目录和分配表里。
    let only_names = own.path().join("names");
    fs::create_dir(&only_names).unwrap();
    fs::write(only_names.join("empty.txt"), b"").unwrap();
    let source = match std::env::var_os("FILE_MANAGER_ONLY_NAMES") {
        Some(_) => only_names,
        None => with_files,
    };
    let written = Arc::new(WrittenFilesystems::default());
    let moved = MovedSources::new(written.clone());
    let running = || FileOperationControls::running(CancellationToken::new());
    let target = removable_disk().join("moved");
    move_path_with_options(&source, target, FileTransferOptions::new(running()), &moved)
        .await
        .unwrap();
    run_program_in("FILE_MANAGER_UNPLUG");
    std::thread::sleep(Duration::from_secs(3));
    let flushed = tokio::time::timeout(PATIENCE, written.flush(&mut running())).await;
    eprintln!("{flushed:?}");
    assert!(flushed.expect("盘没了刷盘还挂着").is_err());
}
