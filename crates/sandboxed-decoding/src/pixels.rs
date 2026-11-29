//! worker 交回来的 RGBA 像素：直接映射它封死的 memfd，不拷贝。封条保证映射期间内容不变、文件不会
//! 变短（不会 SIGBUS），所以按普通只读切片用是安全的。

use std::ops::Deref;
use std::os::fd::OwnedFd;

use memmap2::Mmap;

use crate::memfd::map_sealed;
use crate::protocol::PixelSize;
use crate::ProtocolError;

pub struct SharedPixels {
    map: Mmap,
    size: PixelSize,
}

impl SharedPixels {
    /// 大小必须正好是 `size` 的 RGBA8 字节数。
    pub(crate) fn from_memfd(fd: OwnedFd, size: PixelSize) -> Result<Self, ProtocolError> {
        let expected = size
            .rgba_bytes()
            .ok_or_else(|| ProtocolError::new("invalid pixel size"))?;
        let map = map_sealed(fd, expected as u64)?;
        Ok(Self { map, size })
    }

    pub fn size(&self) -> PixelSize {
        self.size
    }

    /// 交给界面库当图片句柄的字节：引用这份映射，不拷贝。
    pub fn into_bytes(self) -> bytes::Bytes {
        bytes::Bytes::from_owner(self.map)
    }
}

impl Deref for SharedPixels {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.map
    }
}

impl AsRef<[u8]> for SharedPixels {
    fn as_ref(&self) -> &[u8] {
        &self.map
    }
}

impl std::fmt::Debug for SharedPixels {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SharedPixels")
            .field("size", &self.size)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memfd::sealed_memfd;

    fn size(width: u32, height: u32) -> PixelSize {
        PixelSize { width, height }
    }

    #[test]
    fn maps_exactly_sized_sealed_pixels() {
        let fd = sealed_memfd(&[7; 2 * 3 * 4]).unwrap();
        let pixels = SharedPixels::from_memfd(fd, size(2, 3)).unwrap();
        assert_eq!(pixels.len(), 24);
        assert!(pixels.iter().all(|byte| *byte == 7));
        assert_eq!(pixels.into_bytes().len(), 24);
    }

    #[test]
    fn refuses_pixels_of_the_wrong_size() {
        let fd = sealed_memfd(&[0; 20]).unwrap();
        assert!(SharedPixels::from_memfd(fd, size(2, 3)).is_err());
        let fd = sealed_memfd(&[0; 28]).unwrap();
        assert!(SharedPixels::from_memfd(fd, size(2, 3)).is_err());
    }

    #[test]
    fn refuses_empty_and_overflowing_sizes() {
        let fd = sealed_memfd(&[0; 4]).unwrap();
        assert!(SharedPixels::from_memfd(fd, size(0, 1)).is_err());
        let fd = sealed_memfd(&[0; 4]).unwrap();
        assert!(SharedPixels::from_memfd(fd, size(u32::MAX, u32::MAX)).is_err());
    }

    #[test]
    fn refuses_a_plain_file_passed_off_as_pixels() {
        use std::io::Write;
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&[0; 24]).unwrap();
        assert!(SharedPixels::from_memfd(OwnedFd::from(file), size(2, 3)).is_err());
    }
}
