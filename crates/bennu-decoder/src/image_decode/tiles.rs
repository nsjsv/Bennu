//! 超大图放大时不整张解：读一遍原图，切成 256×256 的块写进主程序交来的切块文件，显示时主程序只读
//! 看得见的块。1.08 亿像素的照片整张解要 432 MB，交给显卡又是一份；切块后内存只跟窗口大小有关。
//!
//! 块按文件里存的方向写（顺序写、宽高不是块大小的倍数也不用对齐），同时写两级：原尺寸和每边一半。
//! 布局见 `sandboxed_decoding::tile_layout`；读块、转正在主程序。

use std::fs::File;
use std::os::unix::fs::FileExt;

use image::metadata::Orientation;
use image::{ImageDecoder, ImageFormat};
use sandboxed_decoding::protocol::{PixelSize, TilesInfo};
use sandboxed_decoding::tile_layout::{tile_levels, tiles_file_bytes, TileLevel, TILE_BYTES};

use super::jpeg_rows::JpegFile;
use super::row_reader::{self, RowReader, BAND_ROWS};
use super::{guessed_reader, ImageDecodeError};
use crate::memory_grant;
use crate::source::Source;

const TILE: usize = sandboxed_decoding::tile_layout::TILE_SIZE as usize;

/// 读一遍原图写进 `tiles`（主程序已按转正后的大小定好文件大小）。不能逐行读的格式和写法（WebP、
/// CMYK JPEG、隔行 PNG……）返回 `None`：主程序停在屏幕大小那张。
pub fn build_tiles(source: &Source, tiles: &File) -> Result<Option<TilesInfo>, ImageDecodeError> {
    let Some(format) = guessed_reader(source)?.and_then(|reader| reader.format()) else {
        return Ok(None);
    };
    let orientation = stored_orientation(source, format)?;
    let Some(mut reader) = row_reader::open(source, format)? else {
        return Ok(None);
    };
    let (width, height) = reader.dimensions();
    let stored = PixelSize { width, height };
    if tiles.metadata()?.len() != tiles_file_bytes(stored) {
        return Err(ImageDecodeError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the tiles file does not match the picture size",
        )));
    }
    let [full, half] = tile_levels(stored);
    TileWriter::new(tiles, full, half).write(reader.as_mut())?;
    Ok(Some(TilesInfo {
        stored,
        orientation: orientation.to_exif(),
    }))
}

/// 一遍写完两级块：攒满一排块高的行就切成块顺序写出；每两行平均成一半那级的一行，攒满也写出。
struct TileWriter<'a> {
    file: &'a File,
    full: BandWriter,
    half: BandWriter,
}

impl<'a> TileWriter<'a> {
    fn new(file: &'a File, full: TileLevel, half: TileLevel) -> Self {
        Self {
            file,
            full: BandWriter::new(full),
            half: BandWriter::new(half),
        }
    }

    fn write(mut self, reader: &mut dyn RowReader) -> Result<(), ImageDecodeError> {
        // 两条带加读行的缓冲、读取器自己压着的，合起来一次按预算申请（和缩略图共用一份预算；分两次要，合起来
        // 超过整个预算就永远等不到）。
        memory_grant::reserve(
            reader.held_bytes()
                + (self.full.band.len() + self.half.band.len()) as u64
                + u64::from(self.full.level.stored.0) * 4 * BAND_ROWS as u64,
        );
        let row_bytes = self.full.level.stored.0 as usize * 4;
        let mut rows = vec![0; row_bytes * BAND_ROWS];
        // 一半那级每次要上下两行：上一行先留着，等下一行来了一起平均。
        let mut upper = vec![0; row_bytes];
        let mut has_upper = false;
        let mut half = vec![0; self.half.level.stored.0 as usize * 4];
        loop {
            let read = reader.read_rows(&mut rows)?;
            if read == 0 {
                break;
            }
            for row in rows[..read * row_bytes].chunks_exact(row_bytes) {
                self.full.push_row(self.file, row)?;
                if has_upper {
                    half_row(&upper, Some(row), &mut half);
                    self.half.push_row(self.file, &half)?;
                } else {
                    upper.copy_from_slice(row);
                }
                has_upper = !has_upper;
            }
        }
        if has_upper {
            half_row(&upper, None, &mut half);
            self.half.push_row(self.file, &half)?;
        }
        self.full.flush(self.file)?;
        self.half.flush(self.file)?;
        Ok(())
    }
}

/// 一级的一排块：攒行、满了切块写出。
struct BandWriter {
    level: TileLevel,
    band: Vec<u8>,
    rows: usize,
    tile_row: u32,
}

impl BandWriter {
    fn new(level: TileLevel) -> Self {
        Self {
            level,
            band: vec![0; level.stored.0 as usize * 4 * TILE],
            rows: 0,
            tile_row: 0,
        }
    }

    fn push_row(&mut self, file: &File, row: &[u8]) -> std::io::Result<()> {
        let row_bytes = self.level.stored.0 as usize * 4;
        self.band[self.rows * row_bytes..][..row_bytes].copy_from_slice(row);
        self.rows += 1;
        if self.rows == TILE {
            self.flush(file)?;
        }
        Ok(())
    }

    /// 把攒着的行切块写出（最后一排可能不满）；块里没有图的部分留着不管，读的时候用不到。
    fn flush(&mut self, file: &File) -> std::io::Result<()> {
        if self.rows == 0 {
            return Ok(());
        }
        let row_bytes = self.level.stored.0 as usize * 4;
        let mut block = vec![0; TILE_BYTES as usize];
        for column in 0..self.level.columns() {
            let left = column as usize * TILE * 4;
            let width = (row_bytes - left).min(TILE * 4);
            for y in 0..self.rows {
                block[y * TILE * 4..][..width]
                    .copy_from_slice(&self.band[y * row_bytes + left..][..width]);
            }
            file.write_all_at(&block, self.level.tile_offset(column, self.tile_row))?;
        }
        self.tile_row += 1;
        self.rows = 0;
        Ok(())
    }
}

/// 上下两行（最后一行可能落单）每 2×2 平均成一行写进 `half`，颜色按不透明度加权（透明的边
/// 不会把颜色带黑）。
fn half_row(upper: &[u8], lower: Option<&[u8]>, half: &mut [u8]) {
    let rows = [Some(upper), lower];
    for (x, pixel) in half.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let mut sums = [0u32; 5];
        for source in rows.into_iter().flatten() {
            let pixels = source.as_chunks::<4>().0;
            for &[red, green, blue, alpha] in pixels[2 * x..].iter().take(2) {
                let alpha_weight = u32::from(alpha);
                sums[0] += u32::from(red) * alpha_weight;
                sums[1] += u32::from(green) * alpha_weight;
                sums[2] += u32::from(blue) * alpha_weight;
                sums[3] += alpha_weight;
                sums[4] += 1;
            }
        }
        let [red, green, blue, alpha, count] = sums;
        let color = |channel: u32| {
            (channel + alpha / 2)
                .checked_div(alpha)
                .map_or(0, |value| value as u8)
        };
        *pixel = [
            color(red),
            color(green),
            color(blue),
            ((alpha + count / 2) / count) as u8,
        ];
    }
}

/// 文件里记的方向。JPEG 由 libjpeg 读文件头（image 的 JPEG 解码器一建就把整个文件读进内存）。
fn stored_orientation(
    source: &Source,
    format: ImageFormat,
) -> Result<Orientation, ImageDecodeError> {
    if format == ImageFormat::Jpeg {
        return Ok(
            JpegFile::open(source, 0)?.map_or(Orientation::NoTransforms, |file| file.orientation())
        );
    }
    let Some(reader) = guessed_reader(source)? else {
        return Ok(Orientation::NoTransforms);
    };
    let mut decoder = reader.into_decoder()?;
    Ok(decoder.orientation().unwrap_or(Orientation::NoTransforms))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn built(path: &Path, directory: &Path) -> (File, TilesInfo) {
        let source = Source::open_path(path).unwrap();
        let (width, height) = image::image_dimensions(path).unwrap();
        let tiles_path = directory.join("picture.tiles");
        let tiles = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&tiles_path)
            .unwrap();
        tiles
            .set_len(tiles_file_bytes(PixelSize { width, height }))
            .unwrap();
        let info = build_tiles(&source, &tiles).unwrap().expect("tiled");
        (tiles, info)
    }

    /// 某一级存储方向上 (x, y) 那个像素。
    fn stored_pixel(tiles: &File, level: TileLevel, x: u32, y: u32) -> [u8; 4] {
        let size = sandboxed_decoding::tile_layout::TILE_SIZE;
        let offset =
            level.tile_offset(x / size, y / size) + u64::from(((y % size) * size + x % size) * 4);
        let mut pixel = [0; 4];
        tiles.read_exact_at(&mut pixel, offset).unwrap();
        pixel
    }

    /// 一半那级：每边一半（奇数向上取整），每个像素是 2×2 的平均，颜色按不透明度加权。
    #[test]
    fn the_half_level_averages_two_by_two_weighted_by_opacity() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("picture.png");
        image::RgbaImage::from_fn(5, 3, |x, y| match (x, y) {
            (0, 0) => image::Rgba([200, 0, 0, 255]),
            (1, 0) => image::Rgba([0, 0, 0, 0]),
            (0, 1) => image::Rgba([100, 0, 0, 255]),
            (1, 1) => image::Rgba([0, 0, 0, 0]),
            _ => image::Rgba([10, 20, 30, 255]),
        })
        .save(&path)
        .unwrap();
        let (tiles, info) = built(&path, directory.path());
        let [_, half] = tile_levels(info.stored);

        assert_eq!(half.stored, (3, 2));
        // 透明像素不参与颜色：红是 (200 + 100) / 2，不透明度是四个的平均。
        assert_eq!(stored_pixel(&tiles, half, 0, 0), [150, 0, 0, 128]);
        // 右下角落单的一个像素原样留下。
        assert_eq!(stored_pixel(&tiles, half, 2, 1), [10, 20, 30, 255]);
    }

    /// 真实 JPEG 经系统 libjpeg-turbo 逐行读、切块，和整张解码的一样（两边舍入差几个色阶）。
    #[test]
    fn a_jpeg_is_tiled_from_its_rows() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("photo.jpg");
        image::RgbImage::from_fn(520, 300, |x, y| {
            image::Rgb([x as u8, y as u8, (x / 3) as u8])
        })
        .save(&path)
        .unwrap();
        let (tiles, info) = built(&path, directory.path());
        let [full, _] = tile_levels(info.stored);

        let whole = image::open(&path).unwrap().into_rgba8();
        let largest = whole
            .enumerate_pixels()
            .map(|(x, y, pixel)| {
                let tiled = stored_pixel(&tiles, full, x, y);
                tiled
                    .iter()
                    .zip(pixel.0)
                    .map(|(a, b)| a.abs_diff(b))
                    .max()
                    .unwrap()
            })
            .max();
        assert!(largest <= Some(8), "{largest:?}");
    }

    #[test]
    fn a_tiles_file_of_the_wrong_size_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("picture.png");
        image::RgbaImage::new(40, 30).save(&path).unwrap();
        let tiles = tempfile::tempfile().unwrap();
        tiles.set_len(1).unwrap();
        assert!(build_tiles(&Source::open_path(&path).unwrap(), &tiles).is_err());
    }
}
