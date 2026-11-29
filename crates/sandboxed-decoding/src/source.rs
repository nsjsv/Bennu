//! 交给 worker 解的源：主程序自己打开的一个普通文件，或内存里的字节（封进 memfd）。worker 拿不到路径，
//! 只能读这一个 fd。

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;

use rustix::fs::{FileType, Mode, OFlags};

use crate::memfd::sealed_memfd;

#[derive(Debug)]
pub struct SourceFile(OwnedFd);

impl SourceFile {
    /// 只收普通文件：FIFO、设备交过去会让 worker 卡住或读到不该读的东西。打开时带 `O_NONBLOCK`，
    /// 路径换成了 FIFO 也不会卡在 open 上；验过类型后去掉。
    pub fn open(path: &Path) -> io::Result<Self> {
        let fd = rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
            Mode::empty(),
        )?;
        let stat = rustix::fs::fstat(&fd)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "only regular files can be decoded",
            ));
        }
        rustix::fs::fcntl_setfl(&fd, OFlags::empty())?;
        Ok(Self(fd))
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        sealed_memfd(bytes).map(Self)
    }

    /// 同一个文件再交一次（循环播放的动图重开请求）。两份共用文件偏移，worker 每次从头 seek。
    pub fn try_clone(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }
}

impl AsFd for SourceFile {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_regular_files_only() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("picture.png");
        std::fs::write(&file, b"png").unwrap();
        assert!(SourceFile::open(&file).is_ok());

        assert!(SourceFile::open(directory.path()).is_err());
        assert!(SourceFile::open(Path::new("/dev/zero")).is_err());

        let fifo = directory.path().join("fifo");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            FileType::Fifo,
            Mode::RUSR | Mode::WUSR,
            0,
        )
        .unwrap();
        assert!(
            SourceFile::open(&fifo).is_err(),
            "a FIFO must neither block nor be accepted"
        );
    }

    #[test]
    fn opened_files_are_blocking_again() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("picture.png");
        std::fs::write(&file, b"png").unwrap();
        let source = SourceFile::open(&file).unwrap();
        let flags = rustix::fs::fcntl_getfl(&source).unwrap();
        assert!(!flags.contains(OFlags::NONBLOCK));
    }
}
