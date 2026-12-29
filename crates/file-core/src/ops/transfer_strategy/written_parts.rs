//! 文件里真的写过字的地方：没写过的空洞读出来是 0、不占盘，复制时跳过去，目标里也空着。虚拟机的硬盘看着
//! 一百 GB，写过的常常只有几 GB。

use std::fs::{File, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;

use rustix::fs::{fstatfs, seek, SeekFrom};
use rustix::io::Errno;

use crate::ops::transfer_survey::{BCACHEFS_SUPER_MAGIC, BTRFS_SUPER_MAGIC, XFS_SUPER_MAGIC};

const EXT_SUPER_MAGIC: u64 = 0xef53;
const F2FS_SUPER_MAGIC: u64 = 0xf2f5_2010;
const TMPFS_MAGIC: u64 = 0x0102_1994;
const OVERLAYFS_SUPER_MAGIC: u64 = 0x794c_7630;

/// 这种文件系统（`statfs` 的 `f_type`）报得准空洞在哪、写过多少，跳着写也不用补 0。别的都整份搬：FAT、exFAT 跳着写时内核
/// 要把中间补满 0，一次系统调用能停好几分钟，取消不了；FUSE、网络盘报的占用不准；老的 ZFS 会把刚写完的字报成空洞。
pub(crate) fn keeps_holes(kind: u64) -> bool {
    matches!(
        kind,
        EXT_SUPER_MAGIC
            | BTRFS_SUPER_MAGIC
            | XFS_SUPER_MAGIC
            | BCACHEFS_SUPER_MAGIC
            | F2FS_SUPER_MAGIC
            | TMPFS_MAGIC
            | OVERLAYFS_SUPER_MAGIC
    )
}

/// 文件在盘上占了多少。
pub(crate) fn occupied_bytes(metadata: &Metadata) -> u64 {
    metadata.blocks().saturating_mul(512)
}

/// 从头往后找写过字的地方。
#[derive(Clone, Copy)]
pub(super) struct WrittenParts {
    /// 打开时文件多长。
    length: u64,
    /// 正在搬的这一截到哪；到了再问下一截在哪。
    end: u64,
}

impl WrittenParts {
    pub(super) fn of(source: &File, target: &File) -> io::Result<Self> {
        let metadata = source.metadata()?;
        let may_skip = occupied_bytes(&metadata) < metadata.len()
            && keeps_holes(fstatfs(source)?.f_type as u64)
            && keeps_holes(fstatfs(target)?.f_type as u64);
        Ok(Self {
            length: metadata.len(),
            end: if may_skip { 0 } else { u64::MAX },
        })
    }

    /// `offset` 往后第一处写过字的地方，和这一截从那里起还有多长。后面都没写过的停在文件末尾、长度不限：照常往下读，
    /// 读不到了才算完，复制时还在变长的也不漏。
    pub(super) fn next(
        &mut self,
        source: impl std::os::fd::AsFd,
        offset: u64,
    ) -> rustix::io::Result<(u64, u64)> {
        let mut start = offset;
        if offset >= self.end {
            (start, self.end) = match seek(&source, SeekFrom::Data(offset)) {
                Ok(start) => (start, seek(&source, SeekFrom::Hole(start))?),
                Err(Errno::NXIO) => (self.length.max(offset), u64::MAX),
                Err(error) => return Err(error),
            };
            // 找的时候挪了源自己的读写位置，拨回去：降级到用户态循环时要从头读。
            seek(&source, SeekFrom::Start(0))?;
        }
        Ok((start, self.end - start))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Seek};
    use std::os::unix::fs::FileExt;

    use super::*;

    #[test]
    fn looking_for_holes_leaves_the_file_to_be_read_from_its_beginning() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all_at(b"later", 1 << 20).unwrap();
        let mut written = WrittenParts {
            length: file.metadata().unwrap().len(),
            end: 0,
        };
        let (start, length) = written.next(&file, 0).unwrap();
        assert!(start <= 1 << 20 && start + length == (1 << 20) + 5);
        assert_eq!(
            written.next(&file, start + length).unwrap().0,
            (1 << 20) + 5
        );
        assert_eq!(file.stream_position().unwrap(), 0);
        let mut whole = Vec::new();
        file.read_to_end(&mut whole).unwrap();
        assert!(whole.ends_with(b"later"));
    }
}
