//! 盘写满时各种文件操作：源都还在，目标原来有的都还在，没有半截的文件留下。
//!
//! 要一块小盘，默认不跑：`FILE_MANAGER_SMALL_DISK=<小盘上的空文件夹> cargo test -p file-operations --test full_disk
//! -- --ignored --test-threads 1`。每个测试先把小盘（至少 600 MB）占到只剩要的那么多，做完清掉；btrfs 每个测试换
//! 一块新的（写满过的腾不干净）。文件系统写满时的报错时机各不相同（有的要到刷盘时才报），ext4、btrfs、xfs、vfat、exfat、ntfs 都该跑一遍。

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use file_core::{
    ArchiveCompressionLevel, ArchiveCreationRequest, ArchiveExtractionPlacement,
    ArchiveExtractionRequest, ArchiveFormat, AudioChannelSpec, ConversionRequest, ConversionTarget,
    EncodeTuning, ImageTargetFormat, MediaEdits, OutputLocation, PhotoMetadata, QualitySpec,
    ResizeSpec,
};
use file_operations::{
    run_file_operation, FileOperationCompletion, FileOperationEvent, FileOperationProgressUpdate,
    FileOperationQueue, QueuedFileOperation, QueuedTransfer,
};
use tempfile::TempDir;

mod disk_fixture;
use disk_fixture::{assert_whole, listed, noise, replacing};

const MIB: u64 = 1024 * 1024;
/// 一开始就放不下的：小盘剩多少、文件多大。
const CRAMPED: u64 = 24 * MIB;
const TOO_BIG: usize = 40 * MIB as usize;
/// 开始时放得下、放到一半别的程序把盘占满的：小盘剩多少、文件多大。要大到来得及在半路暂停。
const JUST_ENOUGH: u64 = 440 * MIB;
const JUST_FITS: usize = 400 * MIB as usize;

/// 一开始就放不下、停下来问的，没有人答：算失败。
async fn run(operation: QueuedFileOperation) -> FileOperationCompletion {
    let mut queue = FileOperationQueue::new();
    let id = queue.enqueue(operation);
    let running = queue.poll_driver_launch().unwrap();
    let (events, mut received) = tokio::sync::mpsc::channel(64);
    let answer = tokio::spawn(async move {
        while let Some(event) = received.recv().await {
            if let FileOperationEvent::SpaceShortage { .. } = event {
                queue.fail_unanswered(id);
            }
        }
    });
    let completion = run_file_operation(running, events).await;
    answer.await.unwrap();
    completion
}

struct Disks {
    /// 放得下的盘：源在这里。
    roomy: TempDir,
    /// 快满的小盘：东西往这里放。
    small: TempDir,
    filler: TempDir,
}

fn free_space(path: &Path) -> u64 {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let mut space = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: 路径以零结尾，结果写进够大的缓冲，成功才读。
    let space = unsafe {
        assert_eq!(libc::statvfs(path.as_ptr(), space.as_mut_ptr()), 0);
        space.assume_init()
    };
    space.f_bavail * space.f_frsize
}

impl Disks {
    fn with_free(free: u64) -> Self {
        let mount = PathBuf::from(
            std::env::var_os("FILE_MANAGER_SMALL_DISK").expect("FILE_MANAGER_SMALL_DISK"),
        );
        let small = tempfile::tempdir_in(&mount).unwrap();
        let filler_folder = tempfile::tempdir_in(&mount).unwrap();
        let filler = filler_folder.path().join("filler");
        let block = noise(MIB as usize);
        // 刚删掉的、写着的文件多占着的，有的文件系统提交以后过一会儿才放出来：先提交，隔一下再量。
        let settle = || {
            let mount = fs::File::open(&mount).unwrap();
            // SAFETY: 描述符在这一句里开着。
            assert_eq!(unsafe { libc::syncfs(mount.as_raw_fd()) }, 0);
            std::thread::sleep(std::time::Duration::from_millis(500));
        };
        settle();
        while free_space(&mount) > free {
            let mut filler = fs::File::options()
                .create(true)
                .append(true)
                .open(&filler)
                .unwrap();
            for _ in 0..(free_space(&mount) - free).div_ceil(MIB) {
                filler.write_all(&block).unwrap();
            }
            drop(filler);
            settle();
        }
        Self {
            roomy: tempfile::tempdir().unwrap(),
            small,
            filler: filler_folder,
        }
    }

    /// 别的程序把剩下的地方全占了。
    fn run_out(&self) {
        let mut rest = fs::File::create(self.filler.path().join("rest")).unwrap();
        for size in [256 * 1024, 4096, 1] {
            let block = noise(size);
            while rest
                .write_all(&block)
                .and_then(|()| rest.sync_all())
                .is_ok()
            {}
        }
    }

    fn source(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.roomy.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    /// 小盘上有的东西（相对路径，排好序）。
    fn on_small(&self) -> Vec<String> {
        listed(self.small.path())
    }
}

/// 动手前量过放得下，放到一半（先暂停）别的程序把盘占满了，再接着放。
async fn run_until_space_runs_out(
    operation: QueuedFileOperation,
    disks: &Disks,
) -> FileOperationCompletion {
    let mut queue = FileOperationQueue::new();
    let id = queue.enqueue(operation);
    let running = queue.poll_driver_launch().unwrap();
    let (events, mut received) = tokio::sync::mpsc::channel(64);
    let run = tokio::spawn(run_file_operation(running, events));
    let mut ran_out = false;
    while let Some(event) = received.recv().await {
        if let FileOperationEvent::SpaceShortage { shortage, .. } = &event {
            panic!("一开始就该放得下：{shortage:?}");
        }
        let copying = matches!(
            event,
            FileOperationEvent::Progressed {
                update: FileOperationProgressUpdate::Transfer { bytes: Some(_), .. },
                ..
            }
        );
        if copying && !ran_out {
            ran_out = true;
            queue.pause(id);
            // 正写着的那一块写完才停得下来。
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            disks.run_out();
            queue.resume(id);
        }
    }
    assert!(ran_out, "还没来得及占满就放完了");
    run.await.unwrap()
}

/// 因为盘满失败，话里说得出是盘满（用户看得懂该腾地方）：写到一半满的，或者一开始就看出放不下的。
fn fails_for_space(completion: FileOperationCompletion) {
    match completion {
        FileOperationCompletion::Failed { error, .. } => {
            eprintln!("{error}");
            let says_so = [
                "the disk is full",
                "No space left on device",
                "is free there",
            ];
            assert!(says_so.iter().any(|words| error.contains(words)), "{error}");
        }
        other => panic!("盘满了应该失败：{other:?}"),
    }
}

#[tokio::test]
#[ignore = "requires FILE_MANAGER_SMALL_DISK on a small isolated filesystem"]
async fn a_copy_that_does_not_fit_leaves_no_half_file() {
    let disks = Disks::with_free(JUST_ENOUGH);
    let source = disks.source("big.bin", &noise(JUST_FITS));
    let target = disks.small.path().join("big.bin");
    let transfers = vec![QueuedTransfer::new(source.clone(), target)];
    let copy = QueuedFileOperation::Copy { transfers };
    fails_for_space(run_until_space_runs_out(copy, &disks).await);
    assert_eq!(fs::read(source).unwrap(), noise(JUST_FITS));
    assert_eq!(disks.on_small(), Vec::<String>::new());
}

#[tokio::test]
#[ignore = "requires FILE_MANAGER_SMALL_DISK on a small isolated filesystem"]
async fn a_replacement_that_does_not_fit_leaves_the_old_one() {
    for moving in [false, true] {
        let disks = Disks::with_free(JUST_ENOUGH);
        let source = disks.source("big.bin", &noise(JUST_FITS));
        let target = disks.small.path().join("big.bin");
        fs::write(&target, b"old").unwrap();
        let transfers = vec![replacing(source.clone(), target.clone())];
        let transfer = match moving {
            true => QueuedFileOperation::Move { transfers },
            false => QueuedFileOperation::Copy { transfers },
        };
        fails_for_space(run_until_space_runs_out(transfer, &disks).await);
        assert_eq!(fs::read(source).unwrap(), noise(JUST_FITS));
        assert_eq!(fs::read(target).unwrap(), b"old");
        assert_eq!(disks.on_small(), ["big.bin"]);
    }
}

/// 文件夹里几个文件、每个多大：加起来正好放得下。
const FILES: usize = 100;
const EACH: usize = 4 * MIB as usize;

/// 文件夹搬到一半放不下：每个文件都还在，要么在源里、要么已经搬过去了，都是完整的，没有半截的。
#[tokio::test]
#[ignore = "requires FILE_MANAGER_SMALL_DISK on a small isolated filesystem"]
async fn every_file_of_a_folder_moved_to_a_full_disk_is_whole_somewhere() {
    let disks = Disks::with_free(JUST_ENOUGH);
    for index in 0..FILES {
        disks.source(&format!("album/{index:03}.jpg"), &noise(EACH));
    }
    let source = disks.roomy.path().join("album");
    let target = disks.small.path().join("album");
    let transfers = vec![QueuedTransfer::new(source.clone(), target.clone())];
    let moving = QueuedFileOperation::Move { transfers };
    fails_for_space(run_until_space_runs_out(moving, &disks).await);
    let (kept, moved) = (listed(&source), listed(&target));
    let mut everywhere = [kept.clone(), moved.clone()].concat();
    everywhere.sort();
    everywhere.dedup();
    let names = (0..FILES).map(|index| format!("{index:03}.jpg"));
    assert_eq!(everywhere, names.collect::<Vec<_>>());
    assert_whole(&source, &kept, &noise(EACH));
    assert_whole(&target, &moved, &noise(EACH));
}

/// 换掉一个文件夹时放不下：旧的没动，源一个不少，放了一半的不留着占盘。
#[tokio::test]
#[ignore = "requires FILE_MANAGER_SMALL_DISK on a small isolated filesystem"]
async fn a_folder_replacement_that_does_not_fit_leaves_the_old_folder() {
    let disks = Disks::with_free(JUST_ENOUGH);
    for index in 0..FILES {
        disks.source(&format!("album/{index:03}.jpg"), &noise(EACH));
    }
    let target = disks.small.path().join("album");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("old.txt"), b"old").unwrap();
    let source = disks.roomy.path().join("album");
    let transfers = vec![replacing(source.clone(), target.clone())];
    let moving = QueuedFileOperation::Move { transfers };
    fails_for_space(run_until_space_runs_out(moving, &disks).await);
    assert_eq!(listed(&source).len(), FILES);
    assert_eq!(fs::read(target.join("old.txt")).unwrap(), b"old");
    assert_eq!(listed(&target), ["old.txt"]);
    assert!(!disks.small.path().join(".album.part").exists());
}

#[tokio::test]
#[ignore = "requires FILE_MANAGER_SMALL_DISK on a small isolated filesystem"]
async fn an_archive_that_does_not_fit_is_not_left_behind() {
    for (format, volume_size) in [
        (ArchiveFormat::Zip, None),
        (ArchiveFormat::SevenZip, None),
        (ArchiveFormat::TarGz, None),
        (ArchiveFormat::TarZst, None),
        (ArchiveFormat::Zip, std::num::NonZeroU64::new(2 * MIB)),
        (ArchiveFormat::SevenZip, std::num::NonZeroU64::new(2 * MIB)),
    ] {
        let disks = Disks::with_free(CRAMPED);
        let source = disks.source("big.bin", &noise(TOO_BIG));
        let target = disks
            .small
            .path()
            .join(format!("big.{}", format.extension()));
        let request = ArchiveCreationRequest {
            sources: [source.clone()].into(),
            target,
            format,
            compression_level: ArchiveCompressionLevel::Fast,
            password: None,
            volume_size,
        };
        eprint!("{format:?} {volume_size:?}：");
        fails_for_space(run(QueuedFileOperation::CreateArchive { request }).await);
        assert_eq!(fs::read(source).unwrap(), noise(TOO_BIG));
        assert_eq!(disks.on_small(), Vec::<String>::new());
    }
}

/// 解到放不下：压缩包没动，说得出是盘满。整包解压解出来的留着（出错不删任何东西）；单独取出来的几个，用户的文件夹里
/// 什么也没多。
#[tokio::test]
#[ignore = "requires FILE_MANAGER_SMALL_DISK on a small isolated filesystem"]
async fn an_extraction_that_does_not_fit_says_so() {
    for format in [
        ArchiveFormat::Zip,
        ArchiveFormat::SevenZip,
        ArchiveFormat::TarGz,
        ArchiveFormat::TarZst,
    ] {
        let disks = Disks::with_free(CRAMPED);
        disks.source("album/big.bin", &noise(TOO_BIG));
        let archive = disks
            .roomy
            .path()
            .join(format!("album.{}", format.extension()));
        let request = ArchiveCreationRequest {
            sources: [disks.roomy.path().join("album")].into(),
            target: archive.clone(),
            format,
            compression_level: ArchiveCompressionLevel::Fast,
            password: None,
            volume_size: None,
        };
        let created = run(QueuedFileOperation::CreateArchive { request }).await;
        assert!(
            matches!(created, FileOperationCompletion::Succeeded(_)),
            "{created:?}"
        );
        let packed = fs::read(&archive).unwrap();
        let extraction = |placement| {
            let landing = disks.small.path();
            let request =
                ArchiveExtractionRequest::into_directory(archive.clone(), landing, placement);
            QueuedFileOperation::ExtractArchive {
                request: request.unwrap(),
            }
        };
        eprint!("{format:?}：");
        fails_for_space(run(extraction(ArchiveExtractionPlacement::Smart)).await);
        assert_eq!(fs::read(&archive).unwrap(), packed);
        assert_eq!(disks.on_small(), Vec::<String>::new(), "放不下就还没动手");
        // tar 要解一遍才知道多大，指明解进新文件夹时不先看：写到满为止，解出来的留着。
        if matches!(format, ArchiveFormat::TarGz | ArchiveFormat::TarZst) {
            eprint!("{format:?} 新文件夹：");
            fails_for_space(run(extraction(ArchiveExtractionPlacement::ArchiveFolder)).await);
            assert_eq!(fs::read(&archive).unwrap(), packed);
            fs::remove_dir_all(disks.small.path().join("album")).unwrap();
        }

        let members = vec![archive.join("album/big.bin")];
        eprint!("{format:?} 单个成员：");
        let extraction = QueuedFileOperation::ExtractArchiveMembers {
            sources: members,
            destination: disks.small.path().to_path_buf(),
            password: None,
        };
        fails_for_space(run(extraction).await);
        assert_eq!(disks.on_small(), Vec::<String>::new());
    }
}

#[tokio::test]
#[ignore = "requires FILE_MANAGER_SMALL_DISK on a small isolated filesystem"]
async fn a_conversion_that_does_not_fit_leaves_no_half_file() {
    let disks = Disks::with_free(CRAMPED);
    let side = 3800_u32;
    let mut bitmap = format!("P6\n{side} {side}\n255\n").into_bytes();
    bitmap.extend(noise((side * side * 3) as usize));
    let source = disks.source("photo.ppm", &bitmap);
    let conversion = QueuedFileOperation::Convert {
        requests: vec![ConversionRequest {
            source: source.clone(),
            target: ConversionTarget::Image(ImageTargetFormat::Png),
            quality: QualitySpec::Lossless,
            resize: ResizeSpec::Keep,
            fps_override: None,
            audio_channels: AudioChannelSpec::Keep,
            edits: MediaEdits::default(),
            photo_metadata: PhotoMetadata::Keep,
            output: OutputLocation::Directory(disks.small.path().to_path_buf()),
            tuning: EncodeTuning::default(),
            encoders: file_core::available_conversion_encoders().await,
        }],
    };
    fails_for_space(run(conversion).await);
    assert_eq!(fs::read(source).unwrap(), bitmap);
    assert_eq!(disks.on_small(), Vec::<String>::new());
}

/// 一个字节都不剩时删到这块盘自己的回收站、改名、批量改名：做得成就做成，做不成东西还在原处。
#[tokio::test]
#[ignore = "requires FILE_MANAGER_SMALL_DISK on a small isolated filesystem"]
async fn nothing_is_lost_when_not_a_byte_is_left() {
    let disks = Disks::with_free(CRAMPED);
    let folder = disks.small.path();
    for name in ["a.txt", "b.txt", "c.txt"] {
        fs::write(folder.join(name), name).unwrap();
    }
    disks.run_out();

    let trashed = run(QueuedFileOperation::Trash {
        paths: vec![folder.join("a.txt")],
    })
    .await;
    eprintln!("回收站：{trashed:?}");
    if !matches!(trashed, FileOperationCompletion::Succeeded(_)) {
        assert_eq!(fs::read(folder.join("a.txt")).unwrap(), b"a.txt");
    }
    let renamed = run(QueuedFileOperation::Rename {
        path: folder.join("b.txt"),
        new_name: OsString::from("renamed.txt"),
    })
    .await;
    eprintln!("改名：{renamed:?}");
    let kept = fs::read(folder.join("b.txt")).or_else(|_| fs::read(folder.join("renamed.txt")));
    assert_eq!(kept.unwrap(), b"b.txt");

    let settings = folder.join("c.txt");
    let saved = file_core::whole_file::replace_whole_file(&settings, &"x".repeat(100_000));
    eprintln!("存设置：{saved:?}");
    assert!(saved.is_err());
    assert_eq!(fs::read(settings).unwrap(), b"c.txt");
    eprintln!("小盘上：{:?}", disks.on_small());
}
