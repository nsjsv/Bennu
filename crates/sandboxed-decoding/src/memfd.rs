//! 加了封条的 memfd：交出去以后谁都改不了内容和大小。像素、EXIF、放不进一个数据报的 JSON、内存里的
//! 源文件都这样传。收的一方先验封条：普通文件（比如 worker 把源文件的 fd 冒充结果交回来）验不过。

use std::fs::File;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;

use rustix::fs::{MemfdFlags, SealFlags};

use crate::ProtocolError;

/// 写、缩、扩都封死；再加 `SEAL` 让人去不掉封条。
const SEALS: SealFlags = SealFlags::SHRINK
    .union(SealFlags::GROW)
    .union(SealFlags::WRITE);

/// 把 `bytes` 写进一个新 memfd 并封死。用 `write` 而不是映射后写：封 `WRITE` 时不能还有可写映射，
/// worker 也就不用额外放开映射 memfd 的系统调用。
pub fn sealed_memfd(bytes: &[u8]) -> std::io::Result<OwnedFd> {
    let fd = rustix::fs::memfd_create(
        "bennu-decoded",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )?;
    let mut file = File::from(fd);
    file.write_all(bytes)?;
    rustix::fs::fcntl_add_seals(&file, SEALS | SealFlags::SEAL)?;
    Ok(file.into())
}

/// 正好 `len` 字节（不为 0）的封死的 memfd，只读映射进来，不拷贝。
pub(crate) fn map_sealed(fd: OwnedFd, len: u64) -> Result<memmap2::Mmap, ProtocolError> {
    if len == 0 || sealed_len(&fd, len)? != len {
        return Err(ProtocolError::new("memfd has the wrong size"));
    }
    let len = usize::try_from(len).map_err(|_| ProtocolError::new("memfd is too large"))?;
    // SAFETY: 封了 WRITE/SHRINK/GROW（上面验过）：映射期间谁都改不了内容，也不能截短，映射一直有效。
    unsafe { memmap2::MmapOptions::new().len(len).map(&File::from(fd)) }
        .map_err(|error| ProtocolError::new(error.to_string()))
}

/// 是封死的 memfd、不超过 `max_len` 才返回它的大小。
pub(crate) fn sealed_len(fd: &OwnedFd, max_len: u64) -> Result<u64, ProtocolError> {
    let seals = rustix::fs::fcntl_get_seals(fd)
        .map_err(|_| ProtocolError::new("expected a sealed memfd"))?;
    if !seals.contains(SEALS) {
        return Err(ProtocolError::new("memfd is not sealed"));
    }
    let stat = rustix::fs::fstat(fd).map_err(|error| ProtocolError::new(error.to_string()))?;
    let len = u64::try_from(stat.st_size).map_err(|_| ProtocolError::new("negative size"))?;
    if len > max_len {
        return Err(ProtocolError::new("memfd is larger than allowed"));
    }
    Ok(len)
}

/// 读出封死的 memfd 的全部内容。按偏移读：fd 和写的一方共用文件偏移，写完停在末尾。
pub(crate) fn read_sealed(fd: OwnedFd, max_len: u64) -> Result<Vec<u8>, ProtocolError> {
    let len = sealed_len(&fd, max_len)?;
    let mut bytes = vec![0; usize::try_from(len).map_err(|_| ProtocolError::new("too large"))?];
    File::from(fd)
        .read_exact_at(&mut bytes, 0)
        .map_err(|error| ProtocolError::new(error.to_string()))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_memfd_round_trips_and_cannot_be_changed() {
        let fd = sealed_memfd(b"pixels").unwrap();
        assert_eq!(sealed_len(&fd, 6).unwrap(), 6);
        let file = File::from(fd.try_clone().unwrap());
        assert!(
            file.write_at(b"x", 0).is_err(),
            "sealed memfd must refuse writes"
        );
        assert!(
            file.set_len(1).is_err(),
            "sealed memfd must refuse shrinking"
        );
        assert_eq!(read_sealed(fd, 6).unwrap(), b"pixels");
    }

    #[test]
    fn regular_files_and_unsealed_memfds_are_refused() {
        let file = tempfile::tempfile().unwrap();
        assert!(sealed_len(&OwnedFd::from(file), 10).is_err());

        let unsealed =
            rustix::fs::memfd_create("unsealed", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)
                .unwrap();
        assert!(sealed_len(&unsealed, 10).is_err());
    }

    #[test]
    fn oversized_memfds_are_refused() {
        let fd = sealed_memfd(&[0; 16]).unwrap();
        assert!(sealed_len(&fd, 15).is_err());
    }
}
