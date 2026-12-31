//! 主程序交来的源文件。解码器只能读它；按偏移读，几个读取器交替读互不干扰（同一个 fd 复制出来的
//! fd 共用文件偏移，各自 seek + read 会互相打乱）。

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Source {
    file: Arc<File>,
}

impl Source {
    pub fn new(fd: OwnedFd) -> Self {
        Self {
            file: Arc::new(File::from(fd)),
        }
    }

    /// 测试里直接拿一个本地文件当源（测试不锁死）。
    pub fn open_path(path: &std::path::Path) -> io::Result<Self> {
        Ok(Self {
            file: Arc::new(File::open(path)?),
        })
    }

    /// 从头读的读取器。
    pub fn reader(&self) -> SourceReader {
        SourceReader {
            file: Arc::clone(&self.file),
            position: 0,
        }
    }

    pub fn buffered(&self) -> BufReader<SourceReader> {
        BufReader::new(self.reader())
    }

    pub(crate) fn len(&self) -> io::Result<u64> {
        Ok(self.file.metadata()?.len())
    }

    /// 整个文件只读、私有地映射进来（SQLite 当内存数据库打开，不拷贝）。私有映射之后可以把个别页改成
    /// 可写（写时复制，不碰文件）。
    pub fn map(&self) -> io::Result<memmap2::Mmap> {
        // SAFETY: 别的进程把文件截短再碰到被截掉的部分会 SIGBUS：那只是这个 worker 崩掉，主程序把这次
        // 请求当失败。
        unsafe { memmap2::MmapOptions::new().map_copy_read_only(&*self.file) }
    }

    /// 给 C 库的 `FILE*` 用的一份 fd，从 `start` 读起。只有它用文件偏移，别的读取器都按偏移读。
    pub fn stream_fd(&self, start: u64) -> io::Result<OwnedFd> {
        let fd = self.file.as_fd().try_clone_to_owned()?;
        rustix::fs::seek(&fd, rustix::fs::SeekFrom::Start(start))?;
        Ok(fd)
    }
}

/// 独立位置的读取器：`read` 是 `pread`，不碰文件偏移。
#[derive(Debug)]
pub struct SourceReader {
    file: Arc<File>,
    position: u64,
}

impl SourceReader {
    pub(crate) fn len(&self) -> io::Result<u64> {
        Ok(self.file.metadata()?.len())
    }

    /// 从 `offset` 读满 `buffer`，不动自己的位置。
    pub fn pread_exact(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        self.file.read_exact_at(buffer, offset)
    }
}

impl Read for SourceReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.file.read_at(buffer, self.position)?;
        self.position += read as u64;
        Ok(read)
    }
}

impl Seek for SourceReader {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let target = match position {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(delta) => self.len()?.checked_add_signed(delta),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
        };
        self.position = target.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before the start of the file",
            )
        })?;
        Ok(self.position)
    }
}
