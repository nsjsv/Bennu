//! 主程序一侧的池经真 `bennu-decoder` 进程解图：结果对、并行、崩溃和取消后进程没了、池还能接着用。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sandboxed_decoding::protocol::{
    DecodeBound, PixelSize, RasterSource, WHOLE_DECODE_BUDGET_BYTES,
};
use sandboxed_decoding::tile_layout::{tile_levels, tiles_file_bytes, TILE_SIZE};
use sandboxed_decoding::{BuiltinOutcome, DecodeError, DecoderPool, SourceFile};

fn pool() -> DecoderPool {
    DecoderPool::with_program(Ok(PathBuf::from(env!("CARGO_BIN_EXE_bennu-decoder"))))
}

/// 这些测试都数本进程的 bennu-decoder 子进程，一个一个跑才数得准。
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 本测试进程起的 bennu-decoder，含没回收的僵尸（同时跑的别的测试也算在内，所以各测试只看自己有没有留下多的）。
fn decoder_children() -> Vec<u32> {
    let me = std::process::id();
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                return false;
            };
            // `pid (comm) state ppid ...`：comm 里可能有空格，从最后一个 ')' 往后数。
            let Some((head, rest)) = stat.rsplit_once(')') else {
                return false;
            };
            // 僵尸也算：退出了没人回收（`wait`）的进程会一直占着进程号，池子必须收干净。
            let parent = rest
                .split_whitespace()
                .nth(1)
                .and_then(|ppid| ppid.parse().ok());
            head.ends_with("(bennu-decoder") && parent == Some(me)
        })
        .collect()
}

fn gradient_png(directory: &Path, name: &str, width: u32, height: u32) -> PathBuf {
    let path = directory.join(name);
    image::RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([(x % 256) as u8, (y % 256) as u8, 7, 255])
    })
    .save(&path)
    .unwrap();
    path
}

fn done<T>(outcome: BuiltinOutcome<T>) -> T {
    match outcome {
        BuiltinOutcome::Done(value) => value,
        BuiltinOutcome::NeedsFfmpeg { .. } => panic!("expected a builtin format"),
    }
}

#[tokio::test]
async fn a_running_decoder_has_zero_core_limits() {
    use rustix::process::{getrlimit, Resource};

    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let path = gradient_png(directory.path(), "small.png", 4, 4);
    let source = SourceFile::open(&path).unwrap();
    let parent_limit = getrlimit(Resource::Core);
    let before = decoder_children();
    let pool = pool();
    pool.probe_image(&source, RasterSource::Picture)
        .await
        .unwrap();
    let pid = decoder_children()
        .into_iter()
        .find(|pid| !before.contains(pid))
        .unwrap();
    let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
    let core = limits
        .lines()
        .find_map(|line| line.strip_prefix("Max core file size"))
        .unwrap();
    assert!(core.split_whitespace().eq(["0", "0", "bytes"]), "{core}");
    assert_eq!(getrlimit(Resource::Core), parent_limit);
}

#[tokio::test(flavor = "multi_thread")]
async fn decodes_through_the_sandboxed_process() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let path = gradient_png(directory.path(), "gradient.png", 300, 200);
    let pool = pool();
    let source = SourceFile::open(&path).unwrap();

    let probe = done(
        pool.probe_image(&source, RasterSource::Picture)
            .await
            .unwrap(),
    );
    assert_eq!(
        (probe.width, probe.height, probe.animated),
        (300, 200, false)
    );

    let decoded = done(
        pool.decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
            .await
            .unwrap(),
    );
    assert_eq!((decoded.width, decoded.height), (300, 200));
    assert_eq!(
        decoded.pixels.size(),
        PixelSize {
            width: 300,
            height: 200
        }
    );
    let at = |x: usize, y: usize| &decoded.pixels.as_bytes()[(y * 300 + x) * 4..][..4];
    assert_eq!(at(10, 20), [10, 20, 7, 255]);
    assert_eq!(at(299, 199), [43, 199, 7, 255]);
    assert!(!decoded.has_alpha);

    let small = done(
        pool.decode_image(&source, RasterSource::Picture, DecodeBound::within(30, 30))
            .await
            .unwrap(),
    );
    assert_eq!(
        small.pixels.size(),
        PixelSize {
            width: 30,
            height: 20
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn many_files_decode_in_parallel() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = std::sync::Arc::new(pool());
    let tasks: Vec<_> = (0..16u32)
        .map(|index| {
            let path = gradient_png(directory.path(), &format!("{index}.png"), 64 + index, 48);
            let pool = std::sync::Arc::clone(&pool);
            tokio::spawn(async move {
                let source = SourceFile::open(&path).unwrap();
                done(
                    pool.decode_image(&source, RasterSource::Picture, DecodeBound::within(32, 32))
                        .await
                        .unwrap(),
                )
            })
        })
        .collect();
    for (index, task) in tasks.into_iter().enumerate() {
        assert_eq!(task.await.unwrap().width, 64 + index as u32);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_file_fails_and_the_pool_keeps_working() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let broken = directory.path().join("broken.png");
    let mut bytes = std::fs::read(gradient_png(directory.path(), "whole.png", 64, 64)).unwrap();
    bytes.truncate(bytes.len() / 2);
    std::fs::write(&broken, bytes).unwrap();
    let pool = pool();

    let error = pool
        .decode_image(
            &SourceFile::open(&broken).unwrap(),
            RasterSource::Picture,
            DecodeBound::FULL,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, DecodeError::Failed(_)), "{error:?}");

    let good = gradient_png(directory.path(), "good.png", 8, 8);
    let decoded = pool
        .decode_image(
            &SourceFile::open(&good).unwrap(),
            RasterSource::Picture,
            DecodeBound::FULL,
        )
        .await
        .unwrap();
    assert!(matches!(decoded, BuiltinOutcome::Done(_)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_killed_decoder_is_reported_and_replaced() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    // 整解 6000×6000 要一会儿，够在中途把进程杀掉。
    let big = gradient_png(directory.path(), "big.png", 6000, 6000);
    let pool = pool();
    let before = decoder_children();

    let source = SourceFile::open(&big).unwrap();
    let decode = pool.decode_image(&source, RasterSource::Picture, DecodeBound::FULL);
    let killer = async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        for pid in decoder_children()
            .into_iter()
            .filter(|pid| !before.contains(pid))
        {
            unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        }
    };
    let (outcome, ()) = tokio::join!(decode, killer);
    match outcome {
        Err(DecodeError::Crashed(detail)) => assert!(detail.contains("signal 9"), "{detail}"),
        other => panic!("expected a crash, got {other:?}"),
    }

    let small = gradient_png(directory.path(), "small.png", 4, 4);
    assert!(pool
        .decode_image(
            &SourceFile::open(&small).unwrap(),
            RasterSource::Picture,
            DecodeBound::FULL
        )
        .await
        .is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_a_request_kills_its_decoder() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let big = gradient_png(directory.path(), "big.png", 6000, 6000);
    let pool = pool();
    let before = decoder_children();

    let source = SourceFile::open(&big).unwrap();
    let decode = pool.decode_image(&source, RasterSource::Picture, DecodeBound::FULL);
    assert!(tokio::time::timeout(Duration::from_millis(150), decode)
        .await
        .is_err());

    let deadline = Instant::now() + Duration::from_millis(500);
    while decoder_children().iter().any(|pid| !before.contains(pid)) {
        assert!(
            Instant::now() < deadline,
            "the abandoned decoder is still running"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn idle_decoders_exit() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let path = gradient_png(directory.path(), "small.png", 4, 4);
    let pool = pool();
    let before = decoder_children();
    pool.decode_image(
        &SourceFile::open(&path).unwrap(),
        RasterSource::Picture,
        DecodeBound::FULL,
    )
    .await
    .unwrap();
    assert!(
        decoder_children().iter().any(|pid| !before.contains(pid)),
        "kept for the next file"
    );

    tokio::time::sleep(Duration::from_secs(11)).await;
    assert!(
        decoder_children().iter().all(|pid| before.contains(pid)),
        "idle decoders must not stay around"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_program_is_reported() {
    let _serial = SERIAL.lock().await;
    let pool = DecoderPool::with_program(Err("bennu-decoder is missing".to_owned()));
    let directory = tempfile::tempdir().unwrap();
    let path = gradient_png(directory.path(), "small.png", 4, 4);
    let error = pool
        .decode_image(
            &SourceFile::open(&path).unwrap(),
            RasterSource::Picture,
            DecodeBound::FULL,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, DecodeError::Unavailable(_)), "{error:?}");
}

/// 要缩小的 PNG、JPEG、相机 RAW 里的预览图都边读边缩，不占整图解码的预算：别的图把预算占满了，它们也不用等。
#[tokio::test(flavor = "multi_thread")]
async fn shrinking_a_picture_does_not_wait_for_the_memory_budget() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let png = gradient_png(directory.path(), "screenshot.png", 1200, 800);
    let jpeg = directory.path().join("photo.jpg");
    image::RgbImage::from_fn(1200, 800, |x, y| image::Rgb([x as u8, y as u8, 7]))
        .save(&jpeg)
        .unwrap();
    // 富士 RAF：签名，第 84 字节起是预览图的位置和长度（大端）。
    let preview = std::fs::read(&jpeg).unwrap();
    let mut raf = b"FUJIFILMCCD-RAW ".to_vec();
    raf.resize(84, 0);
    raf.extend(92u32.to_be_bytes());
    raf.extend((preview.len() as u32).to_be_bytes());
    raf.extend(&preview);
    let raw = directory.path().join("shot.raf");
    std::fs::write(&raw, raf).unwrap();

    let pool = pool();
    let _everything = pool
        .memory_budget()
        .reserve(WHOLE_DECODE_BUDGET_BYTES)
        .await;
    for (path, kind) in [
        (&png, RasterSource::Picture),
        (&jpeg, RasterSource::Picture),
        (&raw, RasterSource::CameraRaw),
    ] {
        let source = SourceFile::open(path).unwrap();
        // 只缩一点点（预览常见）也一样。
        let decoding = pool.decode_image(&source, kind, DecodeBound::within(900, 900));
        let decoded = tokio::time::timeout(Duration::from_secs(20), decoding)
            .await
            .unwrap_or_else(|_| panic!("{path:?} waited for the budget"))
            .unwrap();
        let decoded = done(decoded);
        assert_eq!((decoded.width, decoded.height), (1200, 800));
        let pixels = (decoded.pixels.width(), decoded.pixels.height());
        assert_eq!(pixels, (900, 600));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tiles_are_written_into_the_given_file() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let path = gradient_png(directory.path(), "wide.png", 600, 300);
    let pool = pool();
    let upright = PixelSize {
        width: 600,
        height: 300,
    };
    let tiles_path = directory.path().join("tiles");
    let tiles = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&tiles_path)
        .unwrap();
    tiles.set_len(tiles_file_bytes(upright)).unwrap();

    let info = pool
        .build_tiles(&SourceFile::open(&path).unwrap(), &tiles, upright)
        .await
        .unwrap()
        .expect("a PNG can be read row by row");
    assert_eq!(info.stored, upright);
    assert_eq!(info.orientation, 1);

    // 第 0 级第 2 列第 1 行的块左上角是原图 (512, 256)。
    let [full, _half] = tile_levels(upright);
    let mut corner = [0; 4];
    std::os::unix::fs::FileExt::read_exact_at(&tiles, &mut corner, full.tile_offset(2, 1)).unwrap();
    assert_eq!(corner, [(512 % 256) as u8, (256 % 256) as u8, 7, 255]);
    assert_eq!(TILE_SIZE, 256);
}
