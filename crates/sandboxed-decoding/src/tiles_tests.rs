use image::{DynamicImage, RgbaImage};

use super::*;

/// 每个像素的颜色由坐标决定、互不相同，拼错一个都看得出来。
fn coordinates_picture(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([
            (x & 0xff) as u8,
            (y & 0xff) as u8,
            ((x >> 8) | (y >> 8 << 4)) as u8,
            255,
        ])
    })
}

/// 按布局把存储方向的图写成第 0 级的块（worker 写法的简化版，只为测读）。
fn write_full_level(path: &Path, stored: &RgbaImage) -> TilesInfo {
    let size = PixelSize {
        width: stored.width(),
        height: stored.height(),
    };
    let file = File::create(path).unwrap();
    file.set_len(tiles_file_bytes(size)).unwrap();
    let [full, _] = tile_levels(size);
    for (x, y, pixel) in stored.enumerate_pixels() {
        let offset = full.tile_offset(x / TILE_SIZE, y / TILE_SIZE)
            + (((y % TILE_SIZE) * TILE_SIZE + x % TILE_SIZE) * 4) as u64;
        file.write_all_at(&pixel.0, offset).unwrap();
    }
    TilesInfo {
        stored: size,
        orientation: 1,
    }
}

fn assemble(tiled: &TiledImage, level: usize) -> RgbaImage {
    let (width, height) = tiled.level_dimensions(level);
    let (columns, rows) = tiled.tile_grid(level);
    let mut whole = RgbaImage::new(width, height);
    for row in 0..rows {
        for column in 0..columns {
            let tile = tiled.tile(level, column, row).expect("tile");
            image::imageops::replace(
                &mut whole,
                &tile,
                i64::from(column * TILE_SIZE),
                i64::from(row * TILE_SIZE),
            );
        }
    }
    whole
}

/// 块按存储方向写、按显示方向读：八种 EXIF 方向拼回来都和整张转正一样（宽高不是块的倍数）。
#[test]
fn tiles_read_back_upright_for_every_orientation() {
    let directory = tempfile::tempdir().unwrap();
    let picture = coordinates_picture(300, 170);
    for (index, orientation) in [
        Orientation::NoTransforms,
        Orientation::Rotate90,
        Orientation::Rotate180,
        Orientation::Rotate270,
        Orientation::FlipHorizontal,
        Orientation::FlipVertical,
        Orientation::Rotate90FlipH,
        Orientation::Rotate270FlipH,
    ]
    .into_iter()
    .enumerate()
    {
        let path = directory.path().join(format!("{index}.tiles"));
        let mut info = write_full_level(&path, &picture);
        info.orientation = orientation.to_exif();
        let tiled = TiledImage::open_built(path, info).unwrap();
        let mut upright = DynamicImage::ImageRgba8(picture.clone());
        upright.apply_orientation(orientation);

        assert_eq!(
            tiled.dimensions(),
            (upright.width(), upright.height()),
            "{orientation:?}"
        );
        assert!(
            assemble(&tiled, 0) == upright.into_rgba8(),
            "{orientation:?}"
        );
    }
}

#[test]
fn the_tile_file_goes_away_with_the_tiled_image() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("picture.tiles");
    let info = write_full_level(&path, &coordinates_picture(40, 30));
    let tiled = TiledImage::open_built(path.clone(), info).unwrap();
    assert!(path.exists());
    drop(tiled);
    assert!(!path.exists());
}

#[test]
fn a_tile_outside_the_picture_is_an_error() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("picture.tiles");
    let info = write_full_level(&path, &coordinates_picture(40, 30));
    let tiled = TiledImage::open_built(path, info).unwrap();
    assert!(tiled.tile(0, 1, 0).is_err());
}

/// 崩溃、被杀的进程留下的块文件（文件名开头的进程号已经不在）下次切块时删掉，自己的不动。
#[test]
fn files_left_by_exited_processes_are_removed() {
    let directory = tempfile::tempdir().unwrap();
    let stale = directory.path().join("4294967294-0.tiles");
    std::fs::write(&stale, b"left over").unwrap();

    let created = create_tiles_file(
        directory.path(),
        PixelSize {
            width: 40,
            height: 30,
        },
    )
    .unwrap()
    .expect("enough space");

    assert!(!stale.exists());
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    drop(created);
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

/// 用户定的门槛：整张解码超过 64 MB 才切块。
#[test]
fn only_pictures_over_sixty_four_megabytes_are_tiled() {
    use crate::tile_layout::needs_tiling;
    assert!(!needs_tiling(4096, 4096));
    assert!(needs_tiling(4097, 4096));
    assert!(needs_tiling(12000, 9000));
}
