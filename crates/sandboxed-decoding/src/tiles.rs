//! 超大图放大时的切块文件，主程序这一侧：建文件（空间检查、命名、清掉死进程留下的）、交给 worker 写、
//! 按显示方向读块。块是原始 RGBA，读的时候不解析任何东西。最后一份放掉时删文件。

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::metadata::Orientation;
use image::RgbaImage;

use crate::protocol::{PixelSize, TilesInfo};
use crate::tile_layout::{tile_levels, tiles_file_bytes, TileLevel, TILE_BYTES, TILE_SIZE};
use crate::{DecodeError, DecoderPool, SourceFile};

const TILE: usize = TILE_SIZE as usize;
/// 切完还要给磁盘留这么多：块文件有原图像素那么大（1.08 亿像素约 540 MB）。
const FREE_SPACE_MARGIN_BYTES: u64 = 512 << 20;

static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

pub struct TiledImage {
    storage: TilesFile,
    orientation: Orientation,
    /// 每级在存储方向上的大小和在文件里的起点：0 级原尺寸，1 级每边一半。
    levels: [TileLevel; 2],
}

impl TiledImage {
    /// 切 `source`（转正后 `upright` 大）。不能逐行读的格式和写法、磁盘空间不够，返回 `None`：调用方停在
    /// 屏幕大小那张。
    pub async fn build(
        pool: &DecoderPool,
        source: &Path,
        upright: PixelSize,
        directory: PathBuf,
    ) -> Result<Option<Self>, DecodeError> {
        let source =
            SourceFile::open(source).map_err(|error| DecodeError::Open(error.to_string()))?;
        let created = tokio::task::spawn_blocking(move || create_tiles_file(&directory, upright))
            .await
            .map_err(|error| DecodeError::Failed(error.to_string()))?
            .map_err(|error| {
                DecodeError::Failed(format!("could not create the tiles file: {error}"))
            })?;
        let Some(storage) = created else {
            return Ok(None);
        };
        match pool.build_tiles(&source, &storage.file, upright).await? {
            Some(info) => Ok(Some(Self::filled(storage, info))),
            None => Ok(None),
        }
    }

    /// 已经写好的切块文件（测试用：不经 worker 写的）。
    pub fn open_built(path: PathBuf, info: TilesInfo) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).open(&path)?;
        Ok(Self::filled(TilesFile { file, path }, info))
    }

    fn filled(storage: TilesFile, info: TilesInfo) -> Self {
        Self {
            storage,
            orientation: Orientation::from_exif(info.orientation)
                .unwrap_or(Orientation::NoTransforms),
            levels: tile_levels(info.stored),
        }
    }

    /// 转正后的原图大小。
    pub fn dimensions(&self) -> (u32, u32) {
        self.level_dimensions(0)
    }

    /// 第 `level` 级（0 原尺寸，1 每边一半）转正后的大小。
    pub fn level_dimensions(&self, level: usize) -> (u32, u32) {
        let (width, height) = self.levels[level].stored;
        if swaps_axes(self.orientation) {
            (height, width)
        } else {
            (width, height)
        }
    }

    pub fn level_count(&self) -> usize {
        self.levels.len()
    }

    /// 第 `level` 级转正后有几列、几行块。
    pub fn tile_grid(&self, level: usize) -> (u32, u32) {
        let (width, height) = self.level_dimensions(level);
        (width.div_ceil(TILE_SIZE), height.div_ceil(TILE_SIZE))
    }

    /// 第 `level` 级转正后第 `column` 列、第 `row` 行的块（在 [`Self::tile_grid`] 之内）；
    /// 右边和底边的块小一些。
    pub fn tile(&self, level: usize, column: u32, row: u32) -> io::Result<RgbaImage> {
        let layout = self.levels[level];
        let (display_width, display_height) = self.level_dimensions(level);
        let left = column * TILE_SIZE;
        let top = row * TILE_SIZE;
        if left >= display_width || top >= display_height {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "tile outside the picture",
            ));
        }
        let width = TILE_SIZE.min(display_width - left);
        let height = TILE_SIZE.min(display_height - top);
        let map = StoredPosition::new(self.orientation, layout.stored);
        let mut blocks = TileCache::default();
        let mut tile = RgbaImage::new(width, height);
        for (x, y, pixel) in tile.enumerate_pixels_mut() {
            let (stored_x, stored_y) = map.of(left + x, top + y);
            let block = blocks.get(
                &self.storage.file,
                layout,
                stored_x / TILE_SIZE,
                stored_y / TILE_SIZE,
            )?;
            let at = ((stored_y % TILE_SIZE) as usize * TILE + (stored_x % TILE_SIZE) as usize) * 4;
            pixel.0.copy_from_slice(&block[at..at + 4]);
        }
        Ok(tile)
    }
}

/// 切块文件本身：丢掉时删掉（建好还没写完时出错、取消，或者整张图不再显示）。
struct TilesFile {
    file: File,
    path: PathBuf,
}

impl Drop for TilesFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn create_tiles_file(directory: &Path, upright: PixelSize) -> io::Result<Option<TilesFile>> {
    let bytes = tiles_file_bytes(upright);
    fs::create_dir_all(directory)?;
    remove_files_of_exited_processes(directory);
    if available_bytes(directory)? < bytes + FREE_SPACE_MARGIN_BYTES {
        return Ok(None);
    }
    let path = directory.join(format!(
        "{}-{}.tiles",
        std::process::id(),
        NEXT_FILE.fetch_add(1, Ordering::Relaxed)
    ));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    // 先放进会在 Drop 时删文件的结构里：后面出错、取消也不留下半个文件。
    let storage = TilesFile { file, path };
    storage.file.set_len(bytes)?;
    Ok(Some(storage))
}

/// 拼一个显示块时读过的存储块（最多四个），按块坐标留着，同一块不重复读。
#[derive(Default)]
struct TileCache {
    blocks: Vec<((u32, u32), Vec<u8>)>,
}

impl TileCache {
    fn get(&mut self, file: &File, level: TileLevel, column: u32, row: u32) -> io::Result<&[u8]> {
        let position = match self
            .blocks
            .iter()
            .position(|(key, _)| *key == (column, row))
        {
            Some(position) => position,
            None => {
                let mut block = vec![0; TILE_BYTES as usize];
                file.read_exact_at(&mut block, level.tile_offset(column, row))?;
                self.blocks.push(((column, row), block));
                self.blocks.len() - 1
            }
        };
        Ok(&self.blocks[position].1)
    }
}

/// 显示方向上的像素在存储图上的位置，和 image 库 `apply_orientation` 的转法互逆。
struct StoredPosition {
    orientation: Orientation,
    last_x: u32,
    last_y: u32,
}

impl StoredPosition {
    fn new(orientation: Orientation, (width, height): (u32, u32)) -> Self {
        Self {
            orientation,
            last_x: width - 1,
            last_y: height - 1,
        }
    }

    fn of(&self, x: u32, y: u32) -> (u32, u32) {
        match self.orientation {
            Orientation::NoTransforms => (x, y),
            Orientation::Rotate90 => (y, self.last_y - x),
            Orientation::Rotate180 => (self.last_x - x, self.last_y - y),
            Orientation::Rotate270 => (self.last_x - y, x),
            Orientation::FlipHorizontal => (self.last_x - x, y),
            Orientation::FlipVertical => (x, self.last_y - y),
            Orientation::Rotate90FlipH => (y, x),
            Orientation::Rotate270FlipH => (self.last_x - y, self.last_y - x),
        }
    }
}

fn swaps_axes(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

fn available_bytes(directory: &Path) -> io::Result<u64> {
    let stats = rustix::fs::statvfs(directory)?;
    Ok(stats.f_bavail.saturating_mul(stats.f_frsize))
}

/// 上次崩溃、被杀留下的块文件（文件名开头是进程号、那个进程已经不在）删掉。
fn remove_files_of_exited_processes(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|name| name.split('-').next()) else {
            continue;
        };
        if pid.parse::<u32>().is_ok() && !Path::new("/proc").join(pid).exists() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
#[path = "tiles_tests.rs"]
mod tests;
