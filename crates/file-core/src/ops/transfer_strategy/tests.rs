use std::os::unix::fs::{FileExt, MetadataExt};
use std::sync::Arc;

use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::payload_copy::{copy_regular_file_payload, RegularFilePayloadCopy};
use super::{PayloadCopyStrategy, TransferStrategyEngine};
use crate::ops::copy::{CopyProgress, FileOperationControls, FileOperationRunState};
use crate::FileError;

fn running_controls() -> FileOperationControls {
    FileOperationControls::running(CancellationToken::new())
}

#[test]
fn initial_strategy_follows_device_pair() {
    let directory = tempfile::tempdir().unwrap();
    let engine = TransferStrategyEngine::probe(7, directory.path());
    assert_eq!(
        engine.strategy(7, 7),
        PayloadCopyStrategy::KernelClone,
        "同设备对必须从克隆起步"
    );
    assert_eq!(
        engine.strategy(7, 8),
        PayloadCopyStrategy::KernelRange,
        "跨设备对从内核快拷起步,克隆不可跨文件系统"
    );
}

#[test]
fn ladder_downgrades_monotonically_and_never_upgrades() {
    let directory = tempfile::tempdir().unwrap();
    let engine = TransferStrategyEngine::probe(7, directory.path());

    engine.record_kernel_clone_unsupported(7, 7);
    assert_eq!(engine.strategy(7, 7), PayloadCopyStrategy::KernelRange);

    engine.record_kernel_range_unsupported(7, 7);
    assert_eq!(engine.strategy(7, 7), PayloadCopyStrategy::KernelSend);

    engine.record_kernel_send_unsupported(7, 7);
    assert_eq!(engine.strategy(7, 7), PayloadCopyStrategy::UserLoop);

    engine.record_kernel_clone_unsupported(7, 7);
    assert_eq!(
        engine.strategy(7, 7),
        PayloadCopyStrategy::UserLoop,
        "迟到的克隆降级不得把阶梯拉回快路径"
    );
}

#[test]
fn parallelism_follows_device_capabilities_table() {
    // 各设备/挂载形态的并行度阶梯;核数上限同时约束所有形态。
    assert_eq!(parallelism_case(true, false, false, 16), 4);
    assert_eq!(parallelism_case(false, true, false, 16), 2);
    assert_eq!(parallelism_case(false, false, true, 16), 12);
    assert_eq!(parallelism_case(false, false, false, 16), 8);
    assert_eq!(parallelism_case(false, false, true, 4), 4, "核数不足时封顶");
    assert_eq!(
        parallelism_case(false, false, true, 1),
        1,
        "至少保留 1 并发"
    );
}

fn parallelism_case(is_fuse: bool, is_rotational: bool, is_nvme: bool, cpus: usize) -> usize {
    super::parallelism_from_capabilities(is_fuse, is_rotational, is_nvme, cpus)
}

async fn write_random_file(path: &std::path::Path, size: usize) -> Vec<u8> {
    let mut content = vec![0u8; size];
    getrandom::fill(&mut content).unwrap();
    std::fs::write(path, &content).unwrap();
    content
}

#[tokio::test]
async fn payload_copy_preserves_content_on_default_ladder() {
    // 默认阶梯命中的策略依赖宿主文件系统能力(btrfs 走克隆,tmpfs 走快拷),
    // 这里只锁定内容一致性与字节数;具体策略由钉死阶梯的专项用例覆盖。
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.bin");
    let target_path = directory.path().join("target.bin");
    let content = write_random_file(&source_path, 3 * 1024 * 1024).await;
    let source_device = std::fs::symlink_metadata(&source_path).unwrap().dev();
    let engine = TransferStrategyEngine::probe(source_device, directory.path());
    let mut controls = running_controls();

    let outcome = copy_regular_file_payload(RegularFilePayloadCopy {
        source: &source_path,
        target: &target_path,
        source_device,
        bytes_total: content.len() as u64,
        engine: &engine,
        controls: &mut controls,
        progress: None,
    })
    .await
    .unwrap();

    assert_eq!(std::fs::read(&target_path).unwrap(), content);
    assert_eq!(outcome.bytes, content.len() as u64);
}

#[tokio::test]
async fn forced_user_loop_copies_and_second_file_hits_cached_strategy() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.bin");
    let content = write_random_file(&source_path, 1024 * 1024).await;
    let source_device = std::fs::symlink_metadata(&source_path).unwrap().dev();
    let engine = Arc::new(TransferStrategyEngine::probe(
        source_device,
        directory.path(),
    ));
    engine.force_strategy(source_device, source_device, PayloadCopyStrategy::UserLoop);

    for index in 0..2 {
        let mut controls = running_controls();
        let target_path = directory.path().join(format!("target{index}.bin"));
        let outcome = copy_regular_file_payload(RegularFilePayloadCopy {
            source: &source_path,
            target: &target_path,
            source_device,
            bytes_total: content.len() as u64,
            engine: &engine,
            controls: &mut controls,
            progress: None,
        })
        .await
        .unwrap();
        assert_eq!(outcome.strategy, PayloadCopyStrategy::UserLoop);
        assert_eq!(std::fs::read(&target_path).unwrap(), content);
    }
}

/// 跨文件系统时内核快拷报 EXDEV，降到 sendfile：比一块大的文件也整个搬过去，目标从头写起。
#[tokio::test]
async fn a_file_larger_than_one_chunk_is_copied_whole_by_sendfile() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.bin");
    let content = write_random_file(&source_path, 17 * 1024 * 1024 + 123).await;
    let source_device = std::fs::symlink_metadata(&source_path).unwrap().dev();
    let engine = TransferStrategyEngine::probe(source_device, directory.path());
    engine.record_kernel_clone_unsupported(source_device, source_device);
    engine.record_kernel_range_unsupported(source_device, source_device);
    let mut controls = running_controls();

    let target_path = directory.path().join("target.bin");
    let outcome = copy_regular_file_payload(RegularFilePayloadCopy {
        source: &source_path,
        target: &target_path,
        source_device,
        bytes_total: content.len() as u64,
        engine: &engine,
        controls: &mut controls,
        progress: None,
    })
    .await
    .unwrap();

    assert_eq!(outcome.strategy, PayloadCopyStrategy::KernelSend);
    assert_eq!(outcome.bytes, content.len() as u64);
    assert_eq!(std::fs::read(&target_path).unwrap(), content);
}

#[tokio::test]
async fn unsupported_ladder_falls_back_to_user_loop_and_still_copies() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.bin");
    let content = write_random_file(&source_path, 2 * 1024 * 1024).await;
    let source_device = std::fs::symlink_metadata(&source_path).unwrap().dev();
    let engine = TransferStrategyEngine::probe(source_device, directory.path());
    // 同时钉死克隆与快拷都"不支持",模拟老文件系统:阶梯必须一路降级到
    // 用户态循环并完成搬运,而不是报错。
    engine.record_kernel_clone_unsupported(source_device, source_device);
    engine.record_kernel_range_unsupported(source_device, source_device);
    engine.record_kernel_send_unsupported(source_device, source_device);
    let mut controls = running_controls();

    let target_path = directory.path().join("target.bin");
    let outcome = copy_regular_file_payload(RegularFilePayloadCopy {
        source: &source_path,
        target: &target_path,
        source_device,
        bytes_total: content.len() as u64,
        engine: &engine,
        controls: &mut controls,
        progress: None,
    })
    .await
    .unwrap();

    assert_eq!(outcome.strategy, PayloadCopyStrategy::UserLoop);
    assert_eq!(std::fs::read(&target_path).unwrap(), content);
}

#[tokio::test]
async fn progress_events_are_monotonic_and_end_at_total() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.bin");
    let content = write_random_file(&source_path, 9 * 1024 * 1024).await;
    let source_device = std::fs::symlink_metadata(&source_path).unwrap().dev();
    let engine = TransferStrategyEngine::probe(source_device, directory.path());
    // 9 MiB 源 + 4 MiB 缓冲固定产生 3 个进度事件,断言与宿主文件系统无关。
    engine.force_strategy(source_device, source_device, PayloadCopyStrategy::UserLoop);
    let (sender, receiver) = mpsc::unbounded_channel::<CopyProgress>();
    let mut controls = running_controls();

    let target_path = directory.path().join("target.bin");
    copy_regular_file_payload(RegularFilePayloadCopy {
        source: &source_path,
        target: &target_path,
        source_device,
        bytes_total: content.len() as u64,
        engine: &engine,
        controls: &mut controls,
        progress: Some(&sender),
    })
    .await
    .unwrap();
    drop(sender);

    let mut receiver = receiver;
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    // 事件数取决于 tokio fs::File 的内部单次读上限(MAX_BUF,当前 2 MiB),
    // 属于实现细节;这里锁定真正的不变量:开始事件为 0、单调递增、收尾等于总量。
    assert_eq!(events.first().unwrap().bytes_done, 0);
    assert!(
        events
            .windows(2)
            .all(|pair| pair[0].bytes_done < pair[1].bytes_done),
        "进度必须单调递增"
    );
    let last = events.last().unwrap();
    assert_eq!(last.bytes_done, content.len() as u64);
    assert_eq!(last.bytes_total, content.len() as u64);
}

/// 哪几兆写了字、一共几兆长：开头、中间、末尾有没有空洞都过到，还有整个没写过的。
#[tokio::test]
async fn holes_are_skipped_and_stay_holes() {
    const MIB: u64 = 1 << 20;
    let directory = tempfile::tempdir().unwrap();
    let kind = rustix::fs::statfs(directory.path()).unwrap().f_type as u64;
    if !super::keeps_holes(kind) {
        println!("临时文件夹在认不得空洞的盘上，没测");
        return;
    }
    let layouts: [(&[u64], u64); 5] = [
        (&[1, 2, 7], 32),
        (&[0, 9], 32),
        (&[0, 31], 32),
        (&[5], 32),
        (&[], 32),
    ];
    for (index, (parts, length)) in layouts.into_iter().enumerate() {
        let source_path = directory.path().join(format!("source{index}"));
        let source = std::fs::File::create(&source_path).unwrap();
        for part in parts {
            let mut letters = vec![0; MIB as usize];
            getrandom::fill(&mut letters).unwrap();
            source.write_all_at(&letters, part * MIB).unwrap();
        }
        // 不是整块长的。
        source.set_len(length * MIB + 123).unwrap();
        source.sync_all().unwrap();
        let metadata = source.metadata().unwrap();
        for strategy in [
            PayloadCopyStrategy::KernelRange,
            PayloadCopyStrategy::KernelSend,
            PayloadCopyStrategy::UserLoop,
        ] {
            let engine = TransferStrategyEngine::probe(metadata.dev(), directory.path());
            engine.force_strategy(metadata.dev(), metadata.dev(), strategy);
            let (sender, mut receiver) = mpsc::unbounded_channel::<CopyProgress>();
            let target_path = directory.path().join(format!("target{index}-{strategy:?}"));
            let outcome = copy_regular_file_payload(RegularFilePayloadCopy {
                source: &source_path,
                target: &target_path,
                source_device: metadata.dev(),
                bytes_total: metadata.len(),
                engine: &engine,
                controls: &mut running_controls(),
                progress: Some(&sender),
            })
            .await
            .unwrap();
            drop(sender);
            assert_eq!(
                (outcome.strategy, outcome.bytes),
                (strategy, metadata.len())
            );
            let same = std::fs::read(&target_path).unwrap() == std::fs::read(&source_path).unwrap();
            assert!(same, "{parts:?} {strategy:?}");
            let mut completions = 0;
            while let Some(event) = receiver.recv().await {
                completions += usize::from(event.bytes_done == event.bytes_total);
            }
            assert_eq!(completions, 1, "{parts:?} {strategy:?}");
            if strategy != PayloadCopyStrategy::UserLoop {
                let target = std::fs::File::open(&target_path).unwrap();
                target.sync_all().unwrap();
                let occupied = super::occupied_bytes(&target.metadata().unwrap());
                // 有的文件系统写的时候自己多留几兆。
                assert!(
                    occupied <= length * MIB / 2,
                    "{parts:?} {strategy:?} 占了 {occupied}"
                );
            }
        }
    }
}

/// 接收方按“开始事件 + 第一条 done == total”判断单个文件完成：每种策略、
/// 包括空文件，都必须恰好给出一条开始事件和一条完成事件。
#[tokio::test]
async fn every_strategy_reports_one_start_and_one_completion_per_file() {
    let directory = tempfile::tempdir().unwrap();
    for (size, strategy) in [
        (0, None),
        (0, Some(PayloadCopyStrategy::KernelRange)),
        (0, Some(PayloadCopyStrategy::KernelSend)),
        (0, Some(PayloadCopyStrategy::UserLoop)),
        (3 * 1024 * 1024, None),
        (3 * 1024 * 1024, Some(PayloadCopyStrategy::KernelRange)),
        (3 * 1024 * 1024, Some(PayloadCopyStrategy::KernelSend)),
        (3 * 1024 * 1024, Some(PayloadCopyStrategy::UserLoop)),
    ] {
        let source_path = directory.path().join(format!("source-{size}-{strategy:?}"));
        write_random_file(&source_path, size).await;
        let source_device = std::fs::symlink_metadata(&source_path).unwrap().dev();
        let engine = TransferStrategyEngine::probe(source_device, directory.path());
        if let Some(strategy) = strategy {
            engine.force_strategy(source_device, source_device, strategy);
        }
        let (sender, mut receiver) = mpsc::unbounded_channel::<CopyProgress>();
        let mut controls = running_controls();

        copy_regular_file_payload(RegularFilePayloadCopy {
            source: &source_path,
            target: &directory.path().join(format!("target-{size}-{strategy:?}")),
            source_device,
            bytes_total: size as u64,
            engine: &engine,
            controls: &mut controls,
            progress: Some(&sender),
        })
        .await
        .unwrap();
        drop(sender);

        let mut events = Vec::new();
        while let Some(event) = receiver.recv().await {
            events.push(event);
        }
        assert_eq!(events[0].bytes_done, 0, "{size} {strategy:?}");
        let completions = events
            .iter()
            .filter(|event| event.bytes_done == event.bytes_total)
            .count();
        assert_eq!(completions, 1, "{size} {strategy:?}");
        assert_eq!(events.last().unwrap().bytes_done, size as u64);
    }
}

#[tokio::test]
async fn cancel_while_paused_in_user_loop_returns_cancelled() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.bin");
    let content = write_random_file(&source_path, 1024 * 1024).await;
    let source_device = std::fs::symlink_metadata(&source_path).unwrap().dev();
    let engine = Arc::new(TransferStrategyEngine::probe(
        source_device,
        directory.path(),
    ));
    engine.force_strategy(source_device, source_device, PayloadCopyStrategy::UserLoop);

    // 先置为 Paused 再启动复制:循环在首个 wait_until_running 处挂起,随后
    // 取消令牌触发,确定性地命中取消路径,不依赖计时窗口。
    let cancellation = CancellationToken::new();
    let (run_state_sender, run_state) = watch::channel(FileOperationRunState::Running);
    run_state_sender.send_replace(FileOperationRunState::Paused);
    let controls = FileOperationControls::new(cancellation.clone(), run_state);

    let target_path = directory.path().join("target.bin");
    let copy_task = tokio::spawn(async move {
        let mut controls = controls;
        copy_regular_file_payload(RegularFilePayloadCopy {
            source: &source_path,
            target: &target_path,
            source_device,
            bytes_total: content.len() as u64,
            engine: &engine,
            controls: &mut controls,
            progress: None,
        })
        .await
    });
    cancellation.cancel();
    let error = copy_task.await.unwrap().unwrap_err();
    assert!(matches!(error, FileError::Cancelled));
}

/// 内核搬运每块之间让出线程：同一条线程上的进度接收方在文件拷完之前就收到中途的进度（#5）。
/// 单线程运行时里，不让的话接收方要等整个文件拷完才轮到。
#[tokio::test]
async fn progress_of_a_kernel_copy_is_seen_before_the_file_is_done() {
    let directory = tempfile::tempdir().unwrap();
    for strategy in [
        PayloadCopyStrategy::KernelRange,
        PayloadCopyStrategy::KernelSend,
    ] {
        let source_path = directory.path().join(format!("source-{strategy:?}"));
        let content = write_random_file(&source_path, 24 * 1024 * 1024).await;
        let total = content.len() as u64;
        let source_device = std::fs::symlink_metadata(&source_path).unwrap().dev();
        let engine = TransferStrategyEngine::probe(source_device, directory.path());
        engine.force_strategy(source_device, source_device, strategy);
        let (sender, mut receiver) = mpsc::unbounded_channel::<CopyProgress>();
        let midway = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = Arc::clone(&midway);
        let listener = tokio::spawn(async move {
            while let Some(event) = receiver.recv().await {
                if event.bytes_done > 0 && event.bytes_done < event.bytes_total {
                    seen.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
        });
        let mut controls = running_controls();

        let outcome = copy_regular_file_payload(RegularFilePayloadCopy {
            source: &source_path,
            target: &directory.path().join(format!("target-{strategy:?}")),
            source_device,
            bytes_total: total,
            engine: &engine,
            controls: &mut controls,
            progress: Some(&sender),
        })
        .await
        .unwrap();
        let seen_before_done = midway.load(std::sync::atomic::Ordering::SeqCst);
        drop(sender);
        listener.await.unwrap();

        assert_eq!(outcome.strategy, strategy);
        assert!(seen_before_done, "{strategy:?}");
    }
}
