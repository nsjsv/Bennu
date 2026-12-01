//! SVG：解析、量大小、按要的区域和像素渲染。文字要的字体向主程序要（`font_broker`）；SVG 里引用的
//! 外部文件（图片、样式）打不开，按没有处理。

use std::io::Read;
use std::sync::Arc;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{self, fontdb, Options, Tree};
use sandboxed_decoding::protocol::{PixelSize, SvgInfo, SvgView};

use crate::font_broker;
use crate::source::Source;

/// 解析一次能放的最大文件（压缩的 .svgz 解开前）。预览本身有更小的大小上限，这里只是兜底。
const MAX_SVG_BYTES: u64 = 256 << 20;
/// 一次渲染最多这么多像素（主程序按窗口大小要，远小于它）。
const MAX_RENDER_BYTES: usize = 512 << 20;

#[derive(Debug, thiserror::Error)]
pub enum SvgError {
    #[error("could not read SVG: {0}")]
    Read(#[from] std::io::Error),
    #[error("could not parse SVG: {0}")]
    Parse(#[from] usvg::Error),
    #[error("SVG render size {0}×{1} is not allowed")]
    Size(u32, u32),
}

pub struct SvgDocument {
    tree: Tree,
    info: SvgInfo,
}

impl SvgDocument {
    pub fn open(source: &Source) -> Result<Self, SvgError> {
        let mut bytes = Vec::new();
        source
            .reader()
            .take(MAX_SVG_BYTES)
            .read_to_end(&mut bytes)?;
        let options = Options {
            fontdb: Arc::new(fontdb::Database::new()),
            font_resolver: font_broker::resolver(),
            ..Options::default()
        };
        let tree = Tree::from_data(&bytes, &options)?;
        let size = tree.size();
        let info = SvgInfo {
            width: size.width(),
            height: size.height(),
            has_intrinsic_size: has_intrinsic_pixel_size(&bytes),
        };
        Ok(Self { tree, info })
    }

    /// 自己写的 SVG（字体样张），文字用 `fontdb` 里的字体排，不向主程序要字体。
    pub(crate) fn from_markup(markup: &str, fontdb: fontdb::Database) -> Result<Self, SvgError> {
        let options = Options {
            fontdb: Arc::new(fontdb),
            ..Options::default()
        };
        let tree = Tree::from_str(markup, &options)?;
        let size = tree.size();
        let info = SvgInfo {
            width: size.width(),
            height: size.height(),
            has_intrinsic_size: true,
        };
        Ok(Self { tree, info })
    }

    pub fn info(&self) -> SvgInfo {
        self.info
    }

    /// 把 `view`（SVG 坐标）画满 `pixels`，返回直通 alpha 的 RGBA。
    pub fn render(&self, view: SvgView, pixels: PixelSize) -> Result<Vec<u8>, SvgError> {
        let too_large = pixels
            .rgba_bytes()
            .is_none_or(|bytes| bytes > MAX_RENDER_BYTES);
        let mut pixmap = (!too_large)
            .then(|| Pixmap::new(pixels.width, pixels.height))
            .flatten()
            .filter(|_| view.width > 0.0 && view.height > 0.0)
            .ok_or(SvgError::Size(pixels.width, pixels.height))?;
        let scale_x = pixels.width as f32 / view.width;
        let scale_y = pixels.height as f32 / view.height;
        let transform = Transform::from_row(
            scale_x,
            0.0,
            0.0,
            scale_y,
            -view.x * scale_x,
            -view.y * scale_y,
        );
        resvg::render(&self.tree, transform, &mut pixmap.as_mut());
        // tiny-skia 存的是预乘 alpha，主程序和 PNG 都要直通 alpha。
        Ok(pixmap
            .pixels()
            .iter()
            .flat_map(|pixel| {
                let color = pixel.demultiply();
                [color.red(), color.green(), color.blue(), color.alpha()]
            })
            .collect())
    }

    /// 缩略图：整张按最长边 `max_edge` 画（小图也放大，矢量不会糊）。
    pub fn thumbnail(&self, max_edge: u32) -> Result<(PixelSize, Vec<u8>), SvgError> {
        let SvgInfo { width, height, .. } = self.info;
        let max_edge = max_edge.max(1) as f32;
        let scale = (max_edge / width).min(max_edge / height);
        let pixels = PixelSize {
            width: (width * scale).round().max(1.0) as u32,
            height: (height * scale).round().max(1.0) as u32,
        };
        let view = SvgView {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        Ok((pixels, self.render(view, pixels)?))
    }
}

/// 根元素写了绝对的宽高（不是百分比、auto）：1:1 才有意义。
fn has_intrinsic_pixel_size(bytes: &[u8]) -> bool {
    let Ok(source) = std::str::from_utf8(bytes) else {
        return false;
    };
    let Ok(document) = roxmltree::Document::parse(source) else {
        return false;
    };
    let root = document.root_element();
    let Some(width) = root.attribute("width") else {
        return false;
    };
    let Some(height) = root.attribute("height") else {
        return false;
    };
    is_intrinsic_length(width) && is_intrinsic_length(height)
}

fn is_intrinsic_length(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && !value.ends_with('%')
        && !value.eq_ignore_ascii_case("auto")
        && !value.eq_ignore_ascii_case("inherit")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(text: &str) -> SvgDocument {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("picture.svg");
        std::fs::write(&path, text).unwrap();
        SvgDocument::open(&Source::open_path(&path).unwrap()).unwrap()
    }

    #[test]
    fn a_region_is_rendered_at_the_asked_size() {
        let svg = document(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
                <rect x="0" y="0" width="50" height="50" fill="#ff0000"/>
                <rect x="50" y="0" width="50" height="50" fill="#0000ff"/>
            </svg>"##,
        );
        assert_eq!(
            svg.info(),
            SvgInfo {
                width: 100.0,
                height: 50.0,
                has_intrinsic_size: true
            }
        );
        // 只画右半边，放大到 20×20：全是蓝的。
        let view = SvgView {
            x: 50.0,
            y: 0.0,
            width: 50.0,
            height: 50.0,
        };
        let pixels = svg
            .render(
                view,
                PixelSize {
                    width: 20,
                    height: 20,
                },
            )
            .unwrap();
        assert_eq!(pixels.len(), 20 * 20 * 4);
        assert!(pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| *pixel == [0, 0, 255, 255]));
    }

    #[test]
    fn thumbnails_fill_the_longest_edge() {
        let svg = document(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 5" width="100%"/>"#,
        );
        assert!(!svg.info().has_intrinsic_size);
        let (size, _) = svg.thumbnail(256).unwrap();
        assert_eq!(
            size,
            PixelSize {
                width: 256,
                height: 128
            }
        );
    }

    #[test]
    fn absurd_render_sizes_are_refused() {
        let svg = document(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#);
        let view = SvgView {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        assert!(svg
            .render(
                view,
                PixelSize {
                    width: 100_000,
                    height: 100_000
                }
            )
            .is_err());
        assert!(svg
            .render(
                view,
                PixelSize {
                    width: 0,
                    height: 10
                }
            )
            .is_err());
    }
}
