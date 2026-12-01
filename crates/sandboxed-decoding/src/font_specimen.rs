//! 字体预览：字体文件交给 worker，它用这个字体排好样字，回来的是字体信息和一张黑色字迹、透明底的图。
//! 主程序自己不解析字体文件。

use std::os::fd::AsFd;

use crate::decode::{single_pixel_memfd, unexpected, RgbaPixels};
use crate::pool::DecoderPool;
use crate::protocol::{
    FontFacts, Reply, Request, FONT_SPECIMEN_MAX_HEIGHT, FONT_SPECIMEN_MAX_WIDTH,
    FONT_TEXT_MAX_CHARS,
};
use crate::{DecodeError, SourceFile};

#[derive(Debug, Clone)]
pub struct FontSpecimen {
    pub facts: FontFacts,
    /// 黑色字迹、透明底：深色界面用的字色由调用方按这张图的透明度重新着色。
    pub ink: RgbaPixels,
}

impl DecoderPool {
    /// `width` 是样张要多宽（像素）；worker 按它排版，高度由样字行数定。
    pub async fn font_specimen(
        &self,
        font: &SourceFile,
        width: u32,
    ) -> Result<FontSpecimen, DecodeError> {
        let width = width.clamp(1, FONT_SPECIMEN_MAX_WIDTH);
        let received = self
            .request(Request::FontSpecimen { width }, &[font.as_fd()])
            .await?;
        match received.message {
            Reply::FontSpecimen { facts, pixels } => {
                if pixels.width > width || pixels.height > FONT_SPECIMEN_MAX_HEIGHT {
                    return Err(DecodeError::Protocol(
                        "the font specimen is larger than requested".to_owned(),
                    ));
                }
                let ink = single_pixel_memfd(received.fds, pixels).map(RgbaPixels::from_shared)?;
                Ok(FontSpecimen {
                    facts: checked_facts(facts),
                    ink,
                })
            }
            other => Err(unexpected(other)),
        }
    }
}

/// 名字是字体作者写的：控制字符去掉（界面会排它），过长的截断。
fn checked_facts(mut facts: FontFacts) -> FontFacts {
    facts.family = cleaned(facts.family);
    facts.style = facts.style.map(cleaned);
    facts.full_name = facts.full_name.map(cleaned);
    facts.version = facts.version.map(cleaned);
    facts
}

fn cleaned(text: String) -> String {
    text.chars()
        .filter(|ch| !ch.is_control())
        .take(FONT_TEXT_MAX_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::FontOutlines;

    #[test]
    fn names_from_the_font_lose_control_characters_and_are_cut() {
        let facts = checked_facts(FontFacts {
            family: format!("Evil\u{7}\n{}", "x".repeat(FONT_TEXT_MAX_CHARS * 2)),
            style: Some("Bold\u{1b}[2J".to_owned()),
            full_name: None,
            version: Some("1.0".to_owned()),
            glyph_count: 10,
            outlines: FontOutlines::TrueType,
            variable: false,
            monospaced: false,
            faces: 1,
        });
        assert_eq!(facts.family.chars().count(), FONT_TEXT_MAX_CHARS);
        assert!(facts.family.starts_with("Evilxx"));
        assert_eq!(facts.style.as_deref(), Some("Bold[2J"));
        assert_eq!(facts.version.as_deref(), Some("1.0"));
    }
}
