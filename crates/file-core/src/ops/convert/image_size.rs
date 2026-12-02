//! 交出去之前看一张图大不大（文件选择窗口的「缩小大图片」）：解码进程里只看文件头，不解整张。

use std::path::Path;

use sandboxed_decoding::protocol::RasterSource;
use sandboxed_decoding::DecoderPool;

use crate::FileError;

/// 图片的长边（像素）。按文件里存的宽高：转不转方向，长边都一样。
pub async fn image_long_edge(source: &Path, kind: RasterSource) -> Result<u32, FileError> {
    let probe = DecoderPool::shared()
        .probe_picture(source, kind)
        .await
        .map_err(|error| FileError::Convert {
            path: source.to_path_buf(),
            message: error.to_string(),
        })?;
    Ok(probe.width.max(probe.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_long_edge_is_the_larger_side() {
        let folder = tempfile::tempdir().unwrap();
        let picture = folder.path().join("wide.png");
        image::RgbImage::new(300, 100).save(&picture).unwrap();

        assert_eq!(
            image_long_edge(&picture, RasterSource::Picture)
                .await
                .unwrap(),
            300
        );
    }
}
