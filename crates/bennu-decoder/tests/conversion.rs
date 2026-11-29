//! 格式转换的原图经真 `bennu-decoder` 进程：色深、像素类型原样回来。

use std::path::PathBuf;

use image::{DynamicImage, ImageBuffer, LumaA, Rgb};
use sandboxed_decoding::DecoderPool;

fn pool() -> DecoderPool {
    DecoderPool::with_program(Ok(PathBuf::from(env!("CARGO_BIN_EXE_bennu-decoder"))))
}

#[tokio::test(flavor = "multi_thread")]
async fn pictures_keep_their_depth_and_channels() {
    let directory = tempfile::tempdir().unwrap();
    let deep = DynamicImage::ImageRgb16(ImageBuffer::from_fn(5, 3, |x, y| {
        Rgb([x as u16 * 13_001, y as u16 * 21_011, 65_535 - x as u16])
    }));
    let gray_alpha = DynamicImage::ImageLumaA8(ImageBuffer::from_fn(4, 2, |x, y| {
        LumaA([(x * 60) as u8, (y * 200) as u8])
    }));
    let pool = pool();
    for (name, picture) in [("deep.png", deep), ("gray-alpha.png", gray_alpha)] {
        let path = directory.path().join(name);
        picture.save(&path).unwrap();

        let converted = pool.conversion_picture(&path).await.unwrap();

        assert_eq!(converted.color(), picture.color(), "{name}");
        assert_eq!(converted.as_bytes(), picture.as_bytes(), "{name}");
    }
}
