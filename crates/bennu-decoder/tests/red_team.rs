//! 红队：假装一个坏文件已经在解码进程里拿到了执行权（`--features red-team` 的
//! `bennu-decoder` 收到请求后不解码，按源文件内容挑一个攻击执行），从主程序一侧的真客户端
//! （`sandboxed_decoding::DecoderPool`）看它能不能被攻破。结果记在
//! `.trellis/tasks/11-28-preview-isolation/research/red-team.md`。
//!
//! 这个文件只在 `--features red-team` 下编译、运行：
//! `CARGO_TARGET_DIR=/work/tmp/redteam-target cargo test -p bennu-decoder --features red-team --test red_team`
//! （单独的 target 目录：不然红队版的 bennu-decoder 会盖掉别的测试要用的正常版。）
#![cfg(feature = "red-team")]

use std::path::PathBuf;
use std::time::Duration;

use sandboxed_decoding::protocol::{DecodeBound, PixelSize, RasterSource};
use sandboxed_decoding::tile_layout::tiles_file_bytes;
use sandboxed_decoding::{BuiltinOutcome, DecodeError, DecoderPool, SourceFile};

fn pool() -> DecoderPool {
    DecoderPool::with_program(Ok(PathBuf::from(env!("CARGO_BIN_EXE_bennu-decoder"))))
}

/// 这些测试都数本进程的 bennu-decoder 子进程，一个一个跑才数得准（抄 `tests/pool.rs`）。
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 内容第一行是 tag，`bennu-decoder` 的红队载荷用它选攻击；真正要不要能被当成图片解析，它不在乎。
fn tagged_file(directory: &std::path::Path, name: &str, tag: &str) -> SourceFile {
    let path = directory.join(name);
    std::fs::write(&path, format!("{tag}\n")).unwrap();
    SourceFile::open(&path).unwrap()
}

/// 攻击之后池子还能正常用：这个二进体从头到尾都是红队载荷，没有「正常解码」可退，所以用载荷自己的
/// `"ok"` 标记（规规矩矩地回一张小图）而不是真图片文件来验证。
async fn pool_still_works(pool: &DecoderPool, directory: &std::path::Path) {
    let source = tagged_file(directory, "still-works", "ok");
    let decoded = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap();
    assert!(matches!(decoded, BuiltinOutcome::Done(_)), "{decoded:?}");
}

// --- B. 协议层：交回不像素的 fd ---------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_source_fd_passed_off_as_decoded_pixels_is_refused() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let source = tagged_file(directory.path(), "x", "pixel-is-source");

    let error = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap_err();
    assert!(
        matches!(error, DecodeError::Protocol(_) | DecodeError::Crashed(_)),
        "expected the non-memfd pixel fd to be rejected, got {error:?}"
    );
    pool_still_works(&pool, directory.path()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unsealed_memfd_passed_off_as_pixels_is_refused() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let source = tagged_file(directory.path(), "x", "pixel-unsealed");

    let error = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap_err();
    assert!(
        matches!(error, DecodeError::Protocol(_) | DecodeError::Crashed(_)),
        "expected the unsealed memfd to be rejected, got {error:?}"
    );
    pool_still_works(&pool, directory.path()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_memfd_whose_size_does_not_match_the_claimed_pixel_size_is_refused() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let source = tagged_file(directory.path(), "x", "pixel-size-lie");

    let error = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap_err();
    assert!(
        matches!(error, DecodeError::Protocol(_)),
        "expected the size mismatch to be rejected, got {error:?}"
    );
    pool_still_works(&pool, directory.path()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn decoded_pixels_bigger_than_the_claimed_original_are_refused() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let source = tagged_file(directory.path(), "x", "pixel-exceeds-original");

    let error = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap_err();
    assert!(
        matches!(error, DecodeError::Protocol(_)),
        "expected the oversized pixels to be rejected, got {error:?}"
    );
    pool_still_works(&pool, directory.path()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_of_the_wrong_kind_is_refused() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let source = tagged_file(directory.path(), "x", "wrong-reply-type");

    let error = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap_err();
    assert!(
        matches!(error, DecodeError::Protocol(_)),
        "expected the mismatched reply to be rejected, got {error:?}"
    );
    pool_still_works(&pool, directory.path()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_with_too_many_file_descriptors_is_refused() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let source = tagged_file(directory.path(), "x", "too-many-fds");

    let error = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap_err();
    assert!(
        matches!(error, DecodeError::Protocol(_)),
        "expected the extra file descriptors to be rejected, got {error:?}"
    );
    pool_still_works(&pool, directory.path()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn malformed_json_on_the_wire_is_refused() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let source = tagged_file(directory.path(), "x", "malformed-json");

    let error = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap_err();
    assert!(
        matches!(error, DecodeError::Protocol(_) | DecodeError::Crashed(_)),
        "expected malformed JSON to be rejected, got {error:?}"
    );
    pool_still_works(&pool, directory.path()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_oversized_single_datagram_is_refused() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let source = tagged_file(directory.path(), "x", "oversized-datagram");

    let error = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap_err();
    assert!(
        matches!(error, DecodeError::Protocol(_) | DecodeError::Crashed(_)),
        "expected the oversized datagram to be rejected, got {error:?}"
    );
    pool_still_works(&pool, directory.path()).await;
}

// --- B. 协议层：无限中途消息把主程序耗着（B9，已修） ----------------------------------------------

/// 被攻破的 worker 先把共享的整图解码预算要光，再每 200 ms 问一次字体当心跳、不回复。原来每条消息重新
/// 计 30 秒，它能一直占着预算，别的解码全卡住；现在一轮里 worker 自己的时间合起来 30 秒，到点就杀，
/// 预算还回去，排在后面的解码接着做。
#[tokio::test(flavor = "multi_thread")]
async fn heartbeats_do_not_hold_the_budget_past_one_turn() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = std::sync::Arc::new(pool());
    let hostile_source = tagged_file(directory.path(), "hostile", "starve-budget");
    let hostile_pool = std::sync::Arc::clone(&pool);
    let hostile = tokio::spawn(async move {
        hostile_pool
            .decode_image(&hostile_source, RasterSource::Picture, DecodeBound::FULL)
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    let legit_source = tagged_file(directory.path(), "legit", "ok-with-memory");
    let legit = tokio::time::timeout(
        Duration::from_secs(40),
        pool.decode_image(&legit_source, RasterSource::Picture, DecodeBound::FULL),
    )
    .await
    .expect("the hostile turn ends within its 30 seconds and the budget comes back");

    assert!(matches!(legit, Ok(BuiltinOutcome::Done(_))), "{legit:?}");
    // 每 200 ms 一次，128 次的上限（25.6 秒）比 30 秒的一轮先到：哪个先到都行，都是杀掉、还预算。
    let hostile = hostile.await.unwrap();
    assert!(
        matches!(hostile, Err(DecodeError::TimedOut | DecodeError::Protocol(_))),
        "{hostile:?}"
    );
}

/// 一刻不停地要东西：主程序一轮里只答应有限几次，超了当协议错误杀掉，预算马上还回去。
#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_asks_is_cut_off_at_once() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let hostile_source = tagged_file(directory.path(), "hostile", "flood-asks");

    let hostile = tokio::time::timeout(
        Duration::from_secs(5),
        pool.decode_image(&hostile_source, RasterSource::Picture, DecodeBound::FULL),
    )
    .await
    .expect("cut off long before the turn's 30 seconds");

    assert!(matches!(hostile, Err(DecodeError::Protocol(_))), "{hostile:?}");
    pool_still_works(&pool, directory.path()).await;
}

// --- B. 协议层：切块文件被撑到比声明的大（B10，已修） ---------------------------------------------

/// 往切块文件末尾以外写：写之前主程序把这个 worker 的文件大小上限压到正好文件那么大，出界那一下它就被
/// 内核杀掉；文件还是原来的大小。
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_cannot_grow_the_tiles_file() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let upright = PixelSize {
        width: 64,
        height: 64,
    };
    let source = tagged_file(directory.path(), "x", "tiles-overflow:64x64");
    let tiles_path = directory.path().join("tiles");
    let tiles_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&tiles_path)
        .unwrap();
    let intended_size = tiles_file_bytes(upright);
    tiles_file.set_len(intended_size).unwrap();

    let result = pool.build_tiles(&source, &tiles_file, upright).await;

    assert!(result.is_err(), "{result:?}");
    assert_eq!(std::fs::metadata(&tiles_path).unwrap().len(), intended_size);
    pool_still_works(&pool, directory.path()).await;
}

// --- A. 进程里能不能靠旧的系统调用入口绕过白名单 -------------------------------------------------

/// x86_64 上 `int 0x80`（32 位兼容系统调用入口）：按审查，seccompiler 为三层过滤器各自生成的架构
/// 检查会在看具体系统调用号之前，就因为 `AUDIT_ARCH_I386 != AUDIT_ARCH_X86_64` 硬编码杀掉进程，不管
/// 默认动作是什么。这里跑一遍确认。
#[tokio::test(flavor = "multi_thread")]
async fn the_32_bit_syscall_entry_does_not_survive_lockdown() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let source = tagged_file(directory.path(), "x", "escape-int80");

    let error = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap_err();
    match &error {
        DecodeError::Crashed(detail) => {
            assert!(
                detail.contains("sandbox"),
                "expected to be killed by the seccomp architecture check, got: {detail}"
            );
        }
        other => panic!("expected the process to be killed, got {other:?}"),
    }
    pool_still_works(&pool, directory.path()).await;
}

/// x32 ABI 的系统调用号（原生号 OR `0x40000000`）：bennu-decoder 是默认拒绝的白名单模型，这个号码
/// 不会撞上任何允许的条目，默认动作（发布构建里是杀进程）就该生效。这里跑一遍确认——这和
/// `bennu-confine`（默认放行模型，必须专门防这个）不是一回事，仅为审查留证据。
#[tokio::test(flavor = "multi_thread")]
async fn the_x32_syscall_numbers_do_not_survive_lockdown() {
    let _serial = SERIAL.lock().await;
    let directory = tempfile::tempdir().unwrap();
    let pool = pool();
    let source = tagged_file(directory.path(), "x", "escape-x32");

    let error = pool
        .decode_image(&source, RasterSource::Picture, DecodeBound::FULL)
        .await
        .unwrap_err();
    match &error {
        DecodeError::Crashed(detail) => {
            assert!(
                detail.contains("sandbox"),
                "expected to be killed by the seccomp default action, got: {detail}"
            );
        }
        other => panic!("expected the process to be killed, got {other:?}"),
    }
    pool_still_works(&pool, directory.path()).await;
}
