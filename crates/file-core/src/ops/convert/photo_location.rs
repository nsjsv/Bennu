//! 交出去之前去掉照片的拍摄地点（文件选择窗口的选项）：原文件不动，在别处写一份副本。画面原样不重编码，
//! 只换掉 EXIF：解码进程读 EXIF、去掉 GPS 后交回字节，这里用 img-parts 把它换进 JPEG / PNG / WebP 的容器。
//! 别的格式（HEIC、AVIF、TIFF……）换不了 EXIF：有地点时报错，不能当没有原样交出去。

use std::io::Write;
use std::path::{Path, PathBuf};

use img_parts::{DynImage, ImageEXIF};
use sandboxed_decoding::protocol::ExifWithoutLocation;
use sandboxed_decoding::{DecoderPool, SourceFile};

use super::super::entry_creation::create_at_first_available_name;
use crate::{EntryNameKind, FileError};

/// 去掉拍摄地点的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhotoLocationCopy {
    /// 照片里本来就没有拍摄地点：原文件就能交出去。
    NoLocation,
    /// 去掉地点以后的副本放在这。
    Copied(PathBuf),
}

/// 有拍摄地点就在 `output_directory`（不存在先建）里写一份没有地点的副本，名字与原文件同（重名续编号）。
pub async fn copy_without_photo_location(
    source: &Path,
    output_directory: &Path,
) -> Result<PhotoLocationCopy, FileError> {
    let failed = |message: String| FileError::Convert {
        path: source.to_path_buf(),
        message,
    };
    let file = SourceFile::open(source).map_err(|error| failed(error.to_string()))?;
    let exif = match DecoderPool::shared()
        .exif_without_location(&file)
        .await
        .map_err(|error| failed(error.to_string()))?
    {
        ExifWithoutLocation::NoLocation => return Ok(PhotoLocationCopy::NoLocation),
        ExifWithoutLocation::Rewritten(exif) => exif,
    };
    let source = source.to_path_buf();
    let output_directory = output_directory.to_path_buf();
    tokio::task::spawn_blocking(move || write_copy(&source, &output_directory, exif))
        .await
        .map_err(|error| FileError::Convert {
            path: PathBuf::new(),
            message: format!("location removal worker failed: {error}"),
        })?
        .map(PhotoLocationCopy::Copied)
}

fn write_copy(source: &Path, output_directory: &Path, exif: Vec<u8>) -> Result<PathBuf, FileError> {
    let failed = |message: String| FileError::Convert {
        path: source.to_path_buf(),
        message,
    };
    let bytes = std::fs::read(source).map_err(|error| failed(error.to_string()))?;
    let mut image = DynImage::from_bytes(bytes.into())
        .map_err(|error| failed(format!("could not read the image container: {error}")))?
        .ok_or_else(|| failed("this image format cannot have its location removed".to_owned()))?;
    image.set_exif(Some(exif.into()));
    let mut copy = Vec::new();
    image
        .encoder()
        .write_to(&mut copy)
        .map_err(|error| failed(error.to_string()))?;
    let name = source
        .file_name()
        .ok_or_else(|| failed("the photo has no file name".to_owned()))?;
    std::fs::create_dir_all(output_directory).map_err(|error| failed(error.to_string()))?;
    create_at_first_available_name(
        output_directory,
        name,
        EntryNameKind::File,
        |path| {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?
                .write_all(&copy)
        },
        |path, source| FileError::CreateFile { path, source },
    )
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Cursor};

    use exif::experimental::Writer;
    use exif::{Field, In, Rational, Tag, Value};
    use image::ImageEncoder;

    use super::*;

    fn exif_with(fields: &[Field]) -> Vec<u8> {
        let mut writer = Writer::new();
        for field in fields {
            writer.push_field(field);
        }
        let mut bytes = Cursor::new(Vec::new());
        writer.write(&mut bytes, false).unwrap();
        bytes.into_inner()
    }

    fn orientation() -> Field {
        Field {
            tag: Tag::Orientation,
            ifd_num: In::PRIMARY,
            value: Value::Short(vec![6]),
        }
    }

    fn latitude() -> Field {
        Field {
            tag: Tag::GPSLatitude,
            ifd_num: In::PRIMARY,
            value: Value::Rational(vec![
                Rational::from((31, 1)),
                Rational::from((14, 1)),
                Rational::from((0, 1)),
            ]),
        }
    }

    fn jpeg_with_exif(path: &Path, exif: Vec<u8>) {
        let mut encoded = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut encoded)
            .write_image(&[120u8; 8 * 8 * 3], 8, 8, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut jpeg = DynImage::from_bytes(encoded.into()).unwrap().unwrap();
        jpeg.set_exif(Some(exif.into()));
        jpeg.encoder()
            .write_to(std::fs::File::create(path).unwrap())
            .unwrap();
    }

    fn fields_of(path: &Path) -> Vec<Tag> {
        let file = std::fs::File::open(path).unwrap();
        exif::Reader::new()
            .read_from_container(&mut BufReader::new(file))
            .unwrap()
            .fields()
            .map(|field| field.tag)
            .collect()
    }

    #[tokio::test]
    async fn the_copy_loses_the_location_but_keeps_the_orientation_and_the_picture() {
        let folder = tempfile::tempdir().unwrap();
        let photo = folder.path().join("IMG_0001.jpg");
        jpeg_with_exif(&photo, exif_with(&[orientation(), latitude()]));
        let output = folder.path().join("out");

        let copied = copy_without_photo_location(&photo, &output).await.unwrap();

        let PhotoLocationCopy::Copied(copy) = copied else {
            panic!("the photo had a location: {copied:?}");
        };
        assert_eq!(copy, output.join("IMG_0001.jpg"));
        let tags = fields_of(&copy);
        assert!(tags.contains(&Tag::Orientation));
        assert!(!tags.contains(&Tag::GPSLatitude));
        // 原文件不动。
        assert!(fields_of(&photo).contains(&Tag::GPSLatitude));
        // 画面原样：两边的压缩数据（EXIF 以外的部分）一样。
        let scan = |path: &Path| {
            let bytes = std::fs::read(path).unwrap();
            let jpeg = img_parts::jpeg::Jpeg::from_bytes(bytes.into()).unwrap();
            jpeg.segments()
                .iter()
                .filter(|segment| segment.marker() != img_parts::jpeg::markers::APP1)
                .map(|segment| segment.contents().to_vec())
                .collect::<Vec<_>>()
        };
        assert_eq!(scan(&copy), scan(&photo));
    }

    #[tokio::test]
    async fn a_photo_without_a_location_is_handed_out_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let photo = folder.path().join("plain.jpg");
        jpeg_with_exif(&photo, exif_with(&[orientation()]));
        let output = folder.path().join("out");

        assert_eq!(
            copy_without_photo_location(&photo, &output).await.unwrap(),
            PhotoLocationCopy::NoLocation
        );
        assert!(!output.exists());
    }
}
