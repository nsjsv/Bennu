//! 测试用：按路径调解码函数（测试不锁死，直接打开本地文件当源），内置解码器认不得的直接 panic。

use std::path::Path;

use image::ImageFormat;
use sandboxed_decoding::protocol::{DecodeBound, ImageFacts, RasterSource};

use super::jpeg_rows::JpegFile;
use super::row_reader::{self, RowReader};
use super::{Builtin, DecodedImage, ImageDecodeError};
use crate::source::Source;

fn source(path: &Path) -> Source {
    Source::open_path(path).expect("open test file")
}

fn done<T>(builtin: Builtin<T>) -> T {
    match builtin {
        Builtin::Done(value) => value,
        Builtin::NeedsFfmpeg { unsupported } => {
            panic!("expected the builtin decoders to handle it ({unsupported:?})")
        }
    }
}

pub(super) fn decode_image(
    path: &Path,
    kind: RasterSource,
    bound: DecodeBound,
) -> Result<DecodedImage, ImageDecodeError> {
    super::decode_image(&source(path), kind, bound).map(done)
}

pub(super) fn image_dimensions(
    path: &Path,
    kind: RasterSource,
) -> Result<(u32, u32), ImageDecodeError> {
    super::image_dimensions(&source(path), kind).map(done)
}

pub(super) fn image_facts(path: &Path, kind: RasterSource) -> ImageFacts {
    let extension = path.extension().and_then(|extension| extension.to_str());
    super::image_facts(&source(path), kind, extension)
}

pub(super) fn open_rows(
    path: &Path,
    format: ImageFormat,
) -> Result<Option<Box<dyn RowReader>>, ImageDecodeError> {
    row_reader::open(&source(path), format)
}

pub(super) fn open_jpeg(path: &Path) -> Result<Option<JpegFile>, ImageDecodeError> {
    JpegFile::open(&source(path), 0)
}
