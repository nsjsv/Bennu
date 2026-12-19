//! 普通文件 payload 的策略化搬运：克隆 → 内核快拷 → 内核 sendfile → 用户态循环的阶梯执行。

use std::io::{self, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use rustix::fs::{copy_file_range, fadvise, ioctl_ficlone, sendfile, Advice};
use rustix::io::Errno;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::{PayloadCopyStrategy, TransferStrategyEngine};
use crate::ops::copy::{CopyProgress, FileOperationControls, ProgressSender};
use crate::FileError;

/// 内核搬运（`copy_file_range`、`sendfile`）单块搬运量，也是进度最细能报到多细：每块报一次，界面那边按
/// 100 ms 合并。照 KDE 文件管理（KIO 本地复制每次 512 KiB、进度每秒最多十次）：原来 8 MiB 一块，U 盘每秒一两
/// MiB 时要好几秒才动一下。页缓存里拷 512 MiB 量过，同盘 `copy_file_range` 最多慢一成，`sendfile` 不变，真盘上看不出。
const KERNEL_CHUNK_SIZE: usize = 512 * 1024;
/// 用户态循环缓冲：顺序大文件所需系统调用次数比旧 1 MiB 实现少 4 倍。
const USER_LOOP_BUFFER_SIZE: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PayloadCopyOutcome {
    pub strategy: PayloadCopyStrategy,
    pub bytes: u64,
}

/// 把单个普通文件搬运到尚不存在的 `target`（create_new 语义由本函数持有）。
pub struct RegularFilePayloadCopy<'a> {
    pub source: &'a Path,
    pub target: &'a Path,
    pub source_device: u64,
    pub bytes_total: u64,
    pub engine: &'a TransferStrategyEngine,
    pub controls: &'a mut FileOperationControls,
    pub progress: Option<&'a ProgressSender>,
}

pub async fn copy_regular_file_payload(
    copy: RegularFilePayloadCopy<'_>,
) -> Result<PayloadCopyOutcome, FileError> {
    let RegularFilePayloadCopy {
        source,
        target,
        source_device,
        bytes_total,
        engine,
        controls,
        progress,
    } = copy;
    let (source_file, target_file, target_device) = open_payload_files(source, target).await?;
    let copied = copy_into_created_target(
        CreatedTarget {
            source,
            target,
            source_file,
            target_file,
            source_device,
            target_device,
        },
        bytes_total,
        engine,
        controls,
        progress,
    )
    .await;
    if copied.is_err() {
        // 目标是上面刚新建的，没写完就失败、取消了是自己的半成品，删掉不占盘（2026-12-19 用户定）。
        remove_unfinished_target(target).await;
    }
    copied
}

/// 删掉没做完的目标。调用方返回的是复制为什么没成；删不掉是善后没做成，返回值装不下两个错，记警告
/// （同 `trash_info_not_removed`）。已经没了（外层也删一遍）不算错。
pub(crate) async fn remove_unfinished_target(target: &Path) {
    match tokio::fs::remove_file(target).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(
            target: "file_core::copy",
            event = "unfinished_target_not_removed",
            path = %target.display(),
            %error,
            "unfinished copy target could not be removed after the copy failed"
        ),
    }
}

/// 刚打开的源和刚新建的目标。
struct CreatedTarget<'a> {
    source: &'a Path,
    target: &'a Path,
    source_file: File,
    target_file: File,
    source_device: u64,
    target_device: u64,
}

async fn copy_into_created_target(
    created: CreatedTarget<'_>,
    bytes_total: u64,
    engine: &TransferStrategyEngine,
    controls: &mut FileOperationControls,
    progress: Option<&ProgressSender>,
) -> Result<PayloadCopyOutcome, FileError> {
    let CreatedTarget {
        source,
        target,
        mut source_file,
        mut target_file,
        source_device,
        target_device,
    } = created;
    // tokio fs::File 默认单次派发上限 2 MiB,会对缓冲再切半;对齐后
    // 顺序大文件每个缓冲一次系统调用。
    source_file.set_max_buf_size(USER_LOOP_BUFFER_SIZE);
    target_file.set_max_buf_size(USER_LOOP_BUFFER_SIZE);

    // 开始事件先于任何数据：接收方据此知道哪些文件正在搬运；之后第一条
    // done == total 即完成。空文件的 0/0 同时是开始和完成——各策略对空文件
    // 都不发块事件，没有这条，空文件的完成就无从观察。
    if let Some(progress) = progress {
        let _ = progress.send(CopyProgress {
            from: source.to_path_buf(),
            to: target.to_path_buf(),
            bytes_done: 0,
            bytes_total,
        });
    }

    let mut attempted = engine.strategy(source_device, target_device);
    loop {
        let outcome = match attempted {
            PayloadCopyStrategy::KernelClone => {
                try_kernel_clone(
                    source,
                    target,
                    &source_file,
                    &target_file,
                    bytes_total,
                    progress,
                )
                .await
            }
            PayloadCopyStrategy::KernelRange => {
                try_kernel_range(
                    source,
                    target,
                    &source_file,
                    &target_file,
                    controls,
                    progress,
                    bytes_total,
                )
                .await
            }
            PayloadCopyStrategy::KernelSend => {
                try_kernel_send(
                    source,
                    target,
                    &source_file,
                    &target_file,
                    controls,
                    progress,
                    bytes_total,
                )
                .await
            }
            PayloadCopyStrategy::UserLoop => {
                try_user_loop(UserLoopCopy {
                    source,
                    target,
                    source_file: &mut source_file,
                    target_file: &mut target_file,
                    controls,
                    progress,
                    bytes_total,
                })
                .await
            }
        };

        match outcome {
            Ok(outcome) => {
                advise_dont_need(&source_file, &target_file, outcome.strategy);
                return Ok(outcome);
            }
            Err(StrategyFailure::UnsupportedDevice { from }) => {
                match from {
                    PayloadCopyStrategy::KernelClone => {
                        engine.record_kernel_clone_unsupported(source_device, target_device)
                    }
                    PayloadCopyStrategy::KernelRange => {
                        engine.record_kernel_range_unsupported(source_device, target_device)
                    }
                    PayloadCopyStrategy::KernelSend => {
                        engine.record_kernel_send_unsupported(source_device, target_device)
                    }
                    // 用户态循环不依赖任何设备能力，没有可降级的层级。
                    PayloadCopyStrategy::UserLoop => unreachable!(),
                }
                attempted = engine.strategy(source_device, target_device);
                reset_target_for_retry(&mut target_file)
                    .await
                    .map_err(|error_source| copy_error(source, target, error_source))?;
            }
            Err(StrategyFailure::Cancelled) => return Err(FileError::Cancelled),
            Err(StrategyFailure::ApplicationStopping) => Err(FileError::ApplicationStopping)?,
            Err(StrategyFailure::Io(error)) => return Err(copy_error(source, target, error)),
        }
    }
}

/// 打开源、新建目标（create_new）、读目标的设备号：放在线程池的同一趟里做。各走一趟时，
/// 小文件光这三步的线程往返就比搬数据本身还慢。目标设备号在新建之后才拿得到。
async fn open_payload_files(source: &Path, target: &Path) -> Result<(File, File, u64), FileError> {
    let (source, target) = (source.to_path_buf(), target.to_path_buf());
    crate::ops::run_blocking(move || {
        let open = || -> io::Result<_> {
            let source_file = std::fs::File::open(&source)?;
            let target_file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)?;
            let target_device = target_file.metadata()?.dev();
            Ok((
                File::from_std(source_file),
                File::from_std(target_file),
                target_device,
            ))
        };
        open().map_err(|error_source| copy_error(&source, &target, error_source))
    })
    .await
}

enum StrategyFailure {
    /// 设备/文件系统不支持该策略；目标内容已被重置为空，可降级重试。
    UnsupportedDevice {
        from: PayloadCopyStrategy,
    },
    Cancelled,
    ApplicationStopping,
    Io(io::Error),
}

/// 内核快路径"设备/文件系统不支持"的 errno 集合。权限类错误（EPERM/EACCES）
/// 不属于该集合——那是真实失败，降级会掩盖错误。
fn is_unsupported_device_error(error: Errno) -> bool {
    matches!(
        error.raw_os_error(),
        libc::EOPNOTSUPP | libc::EINVAL | libc::EXDEV | libc::ENOSYS | libc::ENOTTY
    )
}

fn control_failure(error: FileError) -> StrategyFailure {
    match error {
        FileError::Cancelled => StrategyFailure::Cancelled,
        FileError::ApplicationStopping => StrategyFailure::ApplicationStopping,
        other => StrategyFailure::Io(io::Error::other(other)),
    }
}

async fn try_kernel_clone(
    source: &Path,
    target: &Path,
    source_file: &File,
    target_file: &File,
    bytes_total: u64,
    progress: Option<&ProgressSender>,
) -> Result<PayloadCopyOutcome, StrategyFailure> {
    // FICLONE 是原子 ioctl：成功即全部数据块已共享，失败即目标保持空文件，
    // 不存在半克隆状态，因此失败后无需清理即可降级重试。
    if let Err(error) = ioctl_ficlone(target_file, source_file) {
        if is_unsupported_device_error(error) {
            return Err(StrategyFailure::UnsupportedDevice {
                from: PayloadCopyStrategy::KernelClone,
            });
        }
        return Err(StrategyFailure::Io(error.into()));
    }
    // 块事件只报真正搬过的字节；空文件的完成已由开始事件 0/0 表达。
    if let Some(progress) = progress.filter(|_| bytes_total > 0) {
        let _ = progress.send(CopyProgress {
            from: source.to_path_buf(),
            to: target.to_path_buf(),
            bytes_done: bytes_total,
            bytes_total,
        });
    }
    Ok(PayloadCopyOutcome {
        strategy: PayloadCopyStrategy::KernelClone,
        bytes: bytes_total,
    })
}

async fn try_kernel_range(
    source: &Path,
    target: &Path,
    source_file: &File,
    target_file: &File,
    controls: &mut FileOperationControls,
    progress: Option<&ProgressSender>,
    bytes_total: u64,
) -> Result<PayloadCopyOutcome, StrategyFailure> {
    // 内核快拷是同步系统调用：本地文件系统上单块为内核内 memcpy（毫秒级），
    // 显式偏移量让 fd 自身偏移保持零点，降级重试无需重新打开。
    let mut source_offset = 0u64;
    let mut target_offset = 0u64;
    let mut bytes_done = 0u64;
    let mut first_chunk = true;
    loop {
        controls
            .wait_until_running()
            .await
            .map_err(control_failure)?;
        match copy_file_range(
            source_file,
            Some(&mut source_offset),
            target_file,
            Some(&mut target_offset),
            KERNEL_CHUNK_SIZE,
        ) {
            Ok(0) => break,
            Ok(moved) => {
                bytes_done += moved as u64;
                first_chunk = false;
                if let Some(progress) = progress {
                    let _ = progress.send(CopyProgress {
                        from: source.to_path_buf(),
                        to: target.to_path_buf(),
                        bytes_done,
                        bytes_total,
                    });
                }
                yield_between_chunks().await;
            }
            Err(error) if first_chunk && is_unsupported_device_error(error) => {
                return Err(StrategyFailure::UnsupportedDevice {
                    from: PayloadCopyStrategy::KernelRange,
                });
            }
            Err(error) => return Err(StrategyFailure::Io(error.into())),
        }
    }
    Ok(PayloadCopyOutcome {
        strategy: PayloadCopyStrategy::KernelRange,
        bytes: bytes_done,
    })
}

/// 内核搬运是同步系统调用，循环里别的地方都不等（运行中的 `wait_until_running` 立刻返回），不让一下的话
/// 整个文件拷完之前一直占着这条工作线程。刚发的进度唤醒的汇总任务排在这条线程上、别的线程拿不走，要等这个
/// 文件拷完才轮到：慢盘上任务进度停好几秒再一下跳一大截（#5，2026-12-13 的录屏：U 盘或机械盘上每秒 20 多
/// MiB，进度停在 208 MiB 六秒，目录体积一直在涨）。
async fn yield_between_chunks() {
    tokio::task::yield_now().await;
}

/// 跨文件系统时的内核搬运：源按显式偏移读，目标从它自己的读写位置（新建的空文件，从 0 开始）往后写；
/// 降级重试前 `reset_target_for_retry` 把位置拨回 0。
async fn try_kernel_send(
    source: &Path,
    target: &Path,
    source_file: &File,
    target_file: &File,
    controls: &mut FileOperationControls,
    progress: Option<&ProgressSender>,
    bytes_total: u64,
) -> Result<PayloadCopyOutcome, StrategyFailure> {
    let mut source_offset = 0u64;
    let mut bytes_done = 0u64;
    let mut first_chunk = true;
    loop {
        controls
            .wait_until_running()
            .await
            .map_err(control_failure)?;
        match sendfile(
            target_file,
            source_file,
            Some(&mut source_offset),
            KERNEL_CHUNK_SIZE,
        ) {
            Ok(0) => break,
            Ok(moved) => {
                bytes_done += moved as u64;
                first_chunk = false;
                if let Some(progress) = progress {
                    let _ = progress.send(CopyProgress {
                        from: source.to_path_buf(),
                        to: target.to_path_buf(),
                        bytes_done,
                        bytes_total,
                    });
                }
                yield_between_chunks().await;
            }
            Err(error) if first_chunk && is_unsupported_device_error(error) => {
                return Err(StrategyFailure::UnsupportedDevice {
                    from: PayloadCopyStrategy::KernelSend,
                });
            }
            Err(error) => return Err(StrategyFailure::Io(error.into())),
        }
    }
    Ok(PayloadCopyOutcome {
        strategy: PayloadCopyStrategy::KernelSend,
        bytes: bytes_done,
    })
}

/// UserLoop 阶梯位的入参集合;字段含义与外层请求一致。
struct UserLoopCopy<'a> {
    source: &'a Path,
    target: &'a Path,
    source_file: &'a mut File,
    target_file: &'a mut File,
    controls: &'a mut FileOperationControls,
    progress: Option<&'a ProgressSender>,
    bytes_total: u64,
}

async fn try_user_loop(
    UserLoopCopy {
        source,
        target,
        source_file,
        target_file,
        controls,
        progress,
        bytes_total,
    }: UserLoopCopy<'_>,
) -> Result<PayloadCopyOutcome, StrategyFailure> {
    let mut buffer = vec![0u8; USER_LOOP_BUFFER_SIZE];
    let mut bytes_done = 0u64;
    loop {
        controls
            .wait_until_running()
            .await
            .map_err(control_failure)?;
        let read = source_file
            .read(&mut buffer)
            .await
            .map_err(StrategyFailure::Io)?;
        if read == 0 {
            break;
        }
        target_file
            .write_all(&buffer[..read])
            .await
            .map_err(StrategyFailure::Io)?;
        bytes_done += read as u64;
        if let Some(progress) = progress {
            let _ = progress.send(CopyProgress {
                from: source.to_path_buf(),
                to: target.to_path_buf(),
                bytes_done,
                bytes_total,
            });
        }
    }
    // tokio fs::File 的写先进内部缓冲、由后台 worker 异步刷入内核;不在此处
    // flush 的话,调用方立刻读取或提交会拿到尚未刷完的部分文件。旧 copy.rs
    // 循环后的 flush 语义由此而来,必须保持。
    target_file.flush().await.map_err(StrategyFailure::Io)?;
    Ok(PayloadCopyOutcome {
        strategy: PayloadCopyStrategy::UserLoop,
        bytes: bytes_done,
    })
}

/// 降级重试前把目标截断回空文件：克隆失败本就未写字节，内核快拷可能
/// 已部分搬运后才遇到不可继续的错误。
async fn reset_target_for_retry(target_file: &mut File) -> Result<(), io::Error> {
    target_file.set_len(0).await?;
    target_file.seek(SeekFrom::Start(0)).await?;
    Ok(())
}

/// 搬运完成后丢弃源端页缓存，避免大文件复制挤掉应用工作集。目标端只有
/// UserLoop 走过完整脏页路径，且 DONTNEED 不会释放脏页（内核等写回），
/// 因此同样安全；错误一律忽略，这是纯优化提示。
fn advise_dont_need(source_file: &File, target_file: &File, strategy: PayloadCopyStrategy) {
    let _ = fadvise(source_file, 0, None, Advice::DontNeed);
    // 目标端只有 sendfile 和 UserLoop 经页缓存写入;DONTNEED 不会释放脏页,安全。
    if matches!(
        strategy,
        PayloadCopyStrategy::KernelSend | PayloadCopyStrategy::UserLoop
    ) {
        let _ = fadvise(target_file, 0, None, Advice::DontNeed);
    }
}

fn copy_error(source: &Path, target: &Path, error_source: impl Into<io::Error>) -> FileError {
    FileError::Copy {
        from: source.to_path_buf(),
        to: target.to_path_buf(),
        source: error_source.into(),
    }
}
