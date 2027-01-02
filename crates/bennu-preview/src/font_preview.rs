//! 字体预览：字体文件交给解码进程排样字（见 `sandboxed_decoding`），这里只拿回字体信息和一张图。
//! 主程序不解析字体文件。

use std::path::PathBuf;

use crate::picture::Picture;
use crate::unreadable::MediaSort;
use bennu_localization::{io_error_text, tr};
use sandboxed_decoding::{DecoderPool, SourceFile};

pub(crate) use sandboxed_decoding::protocol::{FontFacts, FontOutlines};

/// 样张画多宽（像素）：够宽的窗口也不糊，侧边面板里再缩小显示。
const SPECIMEN_WIDTH: u32 = 1200;
/// 深色界面上的字色。
const INK_ON_DARK: [u8; 3] = [0xE6, 0xE1, 0xE5];

#[derive(Debug, Clone)]
pub struct FontPreview {
    pub facts: FontFacts,
    /// 同一张样张两种字色，界面明暗不同挑一张：浅色界面用黑字，深色界面用浅字。
    pub for_light_theme: Picture,
    pub for_dark_theme: Picture,
}

pub(crate) async fn load_font_preview(path: PathBuf) -> Result<FontPreview, String> {
    let font = SourceFile::open(&path)
        .map_err(|error| tr!("Could not open this file: %1", io_error_text(&error)))?;
    let specimen = DecoderPool::shared()
        .font_specimen(&font, SPECIMEN_WIDTH)
        .await
        .map_err(|error| MediaSort::Font.not_decoded(&path, &error))?;
    let (width, height) = (specimen.ink.width(), specimen.ink.height());
    let mut light_ink = specimen.ink.as_bytes().to_vec();
    for pixel in light_ink.as_chunks_mut::<4>().0 {
        pixel[..3].copy_from_slice(&INK_ON_DARK);
    }
    Ok(FontPreview {
        facts: specimen.facts,
        // 解码进程交回的字迹是黑色，直接当浅色界面用的那张，不拷贝。
        for_light_theme: Picture::from_rgba(width, height, specimen.ink.into_bytes()),
        for_dark_theme: Picture::from_rgba(width, height, light_ink),
    })
}
