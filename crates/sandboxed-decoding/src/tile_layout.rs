//! 超大图切块文件的布局，主程序（建文件、读块）和 worker（写块）共用一份算法。
//!
//! 块按文件里存的方向写成 256×256 的 RGBA，顺序排：先原尺寸那级，再每边一半那级。宽高不是块大小的
//! 倍数也按整块占位，读的时候用不到块外那部分。

use crate::protocol::PixelSize;

pub const TILE_SIZE: u32 = 256;
pub const TILE_BYTES: u64 = (TILE_SIZE as u64) * (TILE_SIZE as u64) * 4;
/// 整张解码超过这么大才切块（用户定的门槛）；小的照旧整张解，快也简单。
pub const TILING_THRESHOLD_BYTES: u64 = 64 << 20;

/// 整张解码会不会超过门槛（转正前后像素数一样）。
pub fn needs_tiling(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) * 4 > TILING_THRESHOLD_BYTES
}

/// 一级在存储方向上的大小和在文件里的起点。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileLevel {
    pub stored: (u32, u32),
    pub offset: u64,
}

impl TileLevel {
    pub fn columns(self) -> u32 {
        self.stored.0.div_ceil(TILE_SIZE)
    }

    pub fn tile_offset(self, column: u32, row: u32) -> u64 {
        self.offset + (u64::from(row) * u64::from(self.columns()) + u64::from(column)) * TILE_BYTES
    }

    pub fn bytes(self) -> u64 {
        u64::from(self.columns()) * u64::from(self.stored.1.div_ceil(TILE_SIZE)) * TILE_BYTES
    }
}

/// 0 级原尺寸，1 级每边一半。
pub fn tile_levels(stored: PixelSize) -> [TileLevel; 2] {
    let full = TileLevel {
        stored: (stored.width, stored.height),
        offset: 0,
    };
    let half = TileLevel {
        stored: (stored.width.div_ceil(2), stored.height.div_ceil(2)),
        offset: full.bytes(),
    };
    [full, half]
}

/// 切块文件多大。宽高对调结果不变：主程序只知道转正后的大小，也能先把文件定好大小。
pub fn tiles_file_bytes(size: PixelSize) -> u64 {
    let [full, half] = tile_levels(size);
    full.bytes() + half.bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_size_does_not_depend_on_orientation() {
        let size = |width, height| PixelSize { width, height };
        for (width, height) in [(1, 1), (257, 1000), (12000, 9000), (513, 255)] {
            assert_eq!(
                tiles_file_bytes(size(width, height)),
                tiles_file_bytes(size(height, width))
            );
        }
    }

    #[test]
    fn half_level_starts_after_the_full_level() {
        let [full, half] = tile_levels(PixelSize {
            width: 600,
            height: 300,
        });
        assert_eq!(full.bytes(), 3 * 2 * TILE_BYTES);
        assert_eq!(half.offset, full.bytes());
        assert_eq!(half.stored, (300, 150));
        assert_eq!(full.tile_offset(2, 1), 5 * TILE_BYTES);
    }
}
