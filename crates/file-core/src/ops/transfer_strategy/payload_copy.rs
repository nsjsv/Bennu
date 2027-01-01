//! 普通文件 payload 的策略化搬运：克隆 → 内核快拷 → 内核 sendfile → 用户态循环的阶梯执行。

use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use rustix::fs::{
    copy_file_range, fadvise, ftruncate, ioctl_ficlone, seek, sendfile, Advice, SeekFrom,
};
use rustix::io::Errno;

use super::written_parts::WrittenParts;
use super::{PayloadCopyStrategy, TransferStrategyEngine};
use crate::ops::copy::{CopyProgress, FileOperationControls, ProgressSender};
use crate::FileError;

/// 内核搬运（`copy_file_range`、`sendfile`）单块搬运量，也是进度最细能报到多细：每块报一次，界面那边按
/// 100 ms 合并。原来 8 MiB 一块，U 盘每秒一两
/// MiB 时要好几秒才动一下。页缓存里拷 512 MiB 量过，同盘 `copy_file_range` 最多慢一成，`sendfile` 不变，真盘上看不出。
const KERNEL_CHUNK_SIZE: usize = 512 * 1024;
/// 用户态循环缓冲：顺序大文件所需系统调用次数比旧 1 MiB 实现少 4 倍。
const USER_LOOP_BUFFER_SIZE: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PayloadCopyOutcome {
    pub strategy: PayloadCopyStrategy,
    pub bytes: u64,
}

/// 把单个普通文件搬运到尚不存在的 `target`（create_new 语义由本函数持有）。在阻塞线程里调用：整个文件搬完才回来，
/// 停着的时候这个线程睡着等。
pub struct RegularFilePayloadCopy<'a> {
    pub source: &'a Path,
    pub target: &'a Path,
    pub source_device: u64,
    pub bytes_total: u64,
    pub engine: &'a TransferStrategyEngine,
    pub controls: &'a mut FileOperationControls,
    pub progress: Option<&'a ProgressSender>,
}

pub fn copy_regular_file_payload(
    mut copy: RegularFilePayloadCopy<'_>,
) -> Result<PayloadCopyOutcome, FileError> {
    let created =
        CreatedTarget::open(&copy).map_err(|error| copy_error(copy.source, copy.target, error))?;
    let copied = copy_into_created_target(created, &mut copy);
    if copied.is_err() {
        // 目标是上面刚新建的，没写完就失败、取消了是自己的半成品，删掉不占盘（2026-12-19 用户定）。
        remove_unfinished_target(copy.target);
    }
    copied
}

/// 删掉没做完的目标。调用方返回的是复制为什么没成；删不掉是善后没做成，返回值装不下两个错，记警告
/// （同 `trash_info_not_removed`）。已经没了（外层也删一遍）不算错。
pub(crate) fn remove_unfinished_target(target: &Path) {
    match std::fs::remove_file(target) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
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
struct CreatedTarget {
    source_file: File,
    target_file: File,
    written: WrittenParts,
    target_device: u64,
}

impl CreatedTarget {
    fn open(copy: &RegularFilePayloadCopy<'_>) -> io::Result<Self> {
        let source_file = File::open(copy.source)?;
        let target_file = File::create_new(copy.target)?;
        let written = WrittenParts::of(&source_file, &target_file)?;
        // 目标设备号在新建之后才拿得到。
        let target_device = target_file.metadata()?.dev();
        Ok(Self {
            source_file,
            target_file,
            written,
            target_device,
        })
    }
}

impl RegularFilePayloadCopy<'_> {
    fn report(&self, bytes_done: u64) {
        if let Some(progress) = self.progress {
            let _ = progress.send(CopyProgress {
                from: self.source.to_path_buf(),
                to: self.target.to_path_buf(),
                bytes_done,
                bytes_total: self.bytes_total,
            });
        }
    }
}

fn copy_into_created_target(
    created: CreatedTarget,
    copy: &mut RegularFilePayloadCopy<'_>,
) -> Result<PayloadCopyOutcome, FileError> {
    let CreatedTarget {
        source_file,
        target_file,
        written,
        target_device,
    } = &created;
    let (engine, source_device, target_device) = (copy.engine, copy.source_device, *target_device);
    // 开始事件先于任何数据：接收方据此知道哪些文件正在搬运；之后第一条
    // done == total 即完成。空文件的 0/0 同时是开始和完成——各策略对空文件
    // 都不发块事件，没有这条，空文件的完成就无从观察。
    copy.report(0);

    loop {
        let attempted = engine.strategy(source_device, target_device);
        let moved = match attempted {
            PayloadCopyStrategy::KernelClone => clone_in_kernel(&created, copy),
            PayloadCopyStrategy::KernelRange => {
                move_in_kernel(&created, *written, copy, |offset, most| {
                    let (mut from, mut to) = (offset, offset);
                    let (from, to) = (Some(&mut from), Some(&mut to));
                    copy_file_range(source_file, from, target_file, to, most)
                })
            }
            PayloadCopyStrategy::KernelSend => {
                move_in_kernel(&created, *written, copy, |mut offset, most| {
                    // sendfile 只往目标自己的读写位置写。
                    seek(target_file, SeekFrom::Start(offset))?;
                    sendfile(target_file, source_file, Some(&mut offset), most)
                })
            }
            PayloadCopyStrategy::UserLoop => move_through_buffer(&created, copy),
        };
        match moved {
            Ok(bytes) => {
                engine.record_copied(attempted);
                advise_dont_need(source_file, target_file, attempted);
                return Ok(PayloadCopyOutcome {
                    strategy: attempted,
                    bytes,
                });
            }
            Err(StrategyFailure::UnsupportedDevice) => {
                match attempted {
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
                reset_target_for_retry(target_file)
                    .map_err(|error| copy_error(copy.source, copy.target, error))?;
            }
            Err(StrategyFailure::Stopped(error)) => return Err(error),
            Err(StrategyFailure::Io(error)) => {
                return Err(copy_error(copy.source, copy.target, error))
            }
        }
    }
}

enum StrategyFailure {
    /// 设备/文件系统不支持该策略，可降级重试。
    UnsupportedDevice,
    /// 取消了，或者程序要退出。
    Stopped(FileError),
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

fn clone_in_kernel(
    created: &CreatedTarget,
    copy: &RegularFilePayloadCopy<'_>,
) -> Result<u64, StrategyFailure> {
    // FICLONE 是原子 ioctl：成功即全部数据块已共享，失败即目标保持空文件，
    // 不存在半克隆状态，因此失败后无需清理即可降级重试。
    match ioctl_ficlone(&created.target_file, &created.source_file) {
        Ok(()) => {}
        Err(error) if is_unsupported_device_error(error) => {
            return Err(StrategyFailure::UnsupportedDevice)
        }
        Err(error) => return Err(StrategyFailure::Io(error.into())),
    }
    // 块事件只报真正搬过的字节；空文件的完成已由开始事件 0/0 表达。
    if copy.bytes_total > 0 {
        copy.report(copy.bytes_total);
    }
    Ok(copy.bytes_total)
}

/// 内核里一块块搬：`move_chunk` 从给的位置起搬最多这么多字节，写到目标的同一个位置。没写过字的地方跳过去，目标里
/// 也空着。源自己的读写位置一直在开头，降级重试不用重新打开。
fn move_in_kernel(
    created: &CreatedTarget,
    mut written: WrittenParts,
    copy: &mut RegularFilePayloadCopy<'_>,
    move_chunk: impl Fn(u64, usize) -> rustix::io::Result<usize>,
) -> Result<u64, StrategyFailure> {
    let mut offset = 0u64;
    let mut first_chunk = true;
    loop {
        copy.controls
            .block_until_running()
            .map_err(StrategyFailure::Stopped)?;
        let (start, length) = written
            .next(&created.source_file, offset)
            .map_err(|error| StrategyFailure::Io(error.into()))?;
        let skipped = start > offset;
        offset = start;
        match move_chunk(offset, length.min(KERNEL_CHUNK_SIZE as u64) as usize) {
            Ok(0) => {
                // 末尾是空洞的，没有字写过去把长度撑到那里。
                if skipped {
                    ftruncate(&created.target_file, offset)
                        .map_err(|error| StrategyFailure::Io(error.into()))?;
                    copy.report(offset);
                }
                return Ok(offset);
            }
            Ok(moved) => {
                offset += moved as u64;
                first_chunk = false;
                copy.report(offset);
            }
            Err(error) if first_chunk && is_unsupported_device_error(error) => {
                return Err(StrategyFailure::UnsupportedDevice);
            }
            Err(error) => return Err(StrategyFailure::Io(error.into())),
        }
    }
}

fn move_through_buffer(
    created: &CreatedTarget,
    copy: &mut RegularFilePayloadCopy<'_>,
) -> Result<u64, StrategyFailure> {
    let (mut source_file, mut target_file) = (&created.source_file, &created.target_file);
    let mut buffer = vec![0u8; USER_LOOP_BUFFER_SIZE];
    let mut bytes_done = 0u64;
    loop {
        copy.controls
            .block_until_running()
            .map_err(StrategyFailure::Stopped)?;
        let read = match source_file.read(&mut buffer) {
            Ok(0) => return Ok(bytes_done),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(StrategyFailure::Io(error)),
        };
        target_file
            .write_all(&buffer[..read])
            .map_err(StrategyFailure::Io)?;
        bytes_done += read as u64;
        copy.report(bytes_done);
    }
}

/// 降级重试前把目标截断回空文件：克隆失败本就未写字节，内核快拷可能
/// 已部分搬运后才遇到不可继续的错误。
fn reset_target_for_retry(mut target_file: &File) -> io::Result<()> {
    target_file.set_len(0)?;
    target_file.rewind()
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
