//! SVG 里的文字用的字体。解码进程看不见文件系统，缺字体时向主程序要；这里按界面的字体库挑文件，
//! 打开了传过去。和界面同一份字体库、同一个回退顺序：SVG 里的字和界面上的长得一样。

use std::path::PathBuf;
use std::sync::Arc;

use bennu_theme::font_families::fallback_families;
use iced::advanced::graphics::text::cosmic_text::fontdb;
use iced::advanced::graphics::text::cosmic_text::skrifa::{self, MetadataProvider};
use iced::advanced::graphics::text::svg_font_database;
use sandboxed_decoding::protocol::{FontFamily, FontQuery};
use sandboxed_decoding::{DecoderPool, FontFiles};

/// 定下界面字体以后调一次（字体库复制的是那时候的家族别名）。
pub fn share_interface_fonts() {
    DecoderPool::shared().set_font_files(Arc::new(InterfaceFonts));
}

struct InterfaceFonts;

impl FontFiles for InterfaceFonts {
    fn matching(&self, query: &FontQuery) -> Option<(PathBuf, u32)> {
        let database = svg_font_database();
        // 写的字体都没装时还是要画出来：先衬线（没写字体时 SVG 默认衬线，之前的渲染也这样补），
        // 再界面字体（启动时定下的，一定装着）。
        let families: Vec<fontdb::Family<'_>> = query
            .families
            .iter()
            .map(family)
            .chain([fontdb::Family::Serif, fontdb::Family::SansSerif])
            .collect();
        let id = database.query(&fontdb::Query {
            families: &families,
            weight: fontdb::Weight(query.weight),
            stretch: stretch(query.stretch),
            style: style(query.style),
        })?;
        font_file(&database, id)
    }

    fn covering(&self, ch: char) -> Option<(PathBuf, u32)> {
        let database = svg_font_database();
        let interface = database.family_name(&fontdb::Family::SansSerif).to_owned();
        std::iter::once(interface.as_str())
            .chain(fallback_families(ch))
            .filter_map(|name| {
                database.query(&fontdb::Query {
                    families: &[fontdb::Family::Name(name)],
                    ..fontdb::Query::default()
                })
            })
            .find(|&id| has_char(&database, id, ch))
            .and_then(|id| font_file(&database, id))
    }
}

fn family(family: &FontFamily) -> fontdb::Family<'_> {
    match family {
        FontFamily::Named(name) => fontdb::Family::Name(name),
        FontFamily::Serif => fontdb::Family::Serif,
        FontFamily::SansSerif => fontdb::Family::SansSerif,
        FontFamily::Cursive => fontdb::Family::Cursive,
        FontFamily::Fantasy => fontdb::Family::Fantasy,
        FontFamily::Monospace => fontdb::Family::Monospace,
    }
}

fn style(style: u8) -> fontdb::Style {
    match style {
        1 => fontdb::Style::Italic,
        2 => fontdb::Style::Oblique,
        _ => fontdb::Style::Normal,
    }
}

fn stretch(stretch: u8) -> fontdb::Stretch {
    match stretch {
        1 => fontdb::Stretch::UltraCondensed,
        2 => fontdb::Stretch::ExtraCondensed,
        3 => fontdb::Stretch::Condensed,
        4 => fontdb::Stretch::SemiCondensed,
        6 => fontdb::Stretch::SemiExpanded,
        7 => fontdb::Stretch::Expanded,
        8 => fontdb::Stretch::ExtraExpanded,
        9 => fontdb::Stretch::UltraExpanded,
        _ => fontdb::Stretch::Normal,
    }
}

/// 只看字符表（字体库映射文件，不整个读进来）。
fn has_char(database: &fontdb::Database, id: fontdb::ID, ch: char) -> bool {
    database.with_face_data(id, |bytes, index| {
        skrifa::FontRef::from_index(bytes, index).is_ok_and(|font| font.charmap().map(ch).is_some())
    }) == Some(true)
}

fn font_file(database: &fontdb::Database, id: fontdb::ID) -> Option<(PathBuf, u32)> {
    let (source, index) = database.face_source(id)?;
    match source {
        fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => Some((path, index)),
        // 程序里嵌的备用字体（系统一个字体都没有时才用到）：没有文件可传。
        fontdb::Source::Binary(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use sandboxed_decoding::{decoder_program, SourceFile};

    use super::*;

    /// 解码进程自己打不开字体：主程序不给字体时字画不出来，给了界面字体库就画得出（汉字走回退）。
    #[tokio::test]
    async fn svg_text_is_drawn_with_fonts_handed_over_by_the_main_program() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("text.svg");
        std::fs::write(
            &path,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="60"><text x="10" y="45" font-size="40" font-family="sans-serif">Hi 你好</text></svg>"#,
        )
        .unwrap();
        let source = SourceFile::open(&path).unwrap();
        let opaque_pixels = |pixels: &sandboxed_decoding::RgbaPixels| {
            pixels
                .as_bytes()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[3] == 255)
                .count()
        };

        let without_fonts = DecoderPool::with_program(decoder_program());
        let blank = without_fonts.svg_thumbnail(&source, 240).await.unwrap();
        assert_eq!(opaque_pixels(&blank), 0);

        let with_fonts = DecoderPool::with_program(decoder_program());
        with_fonts.set_font_files(Arc::new(InterfaceFonts));
        let latin_only = r#"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="60"><text x="10" y="45" font-size="40" font-family="sans-serif">Hi</text></svg>"#;
        let latin_path = directory.path().join("latin.svg");
        std::fs::write(&latin_path, latin_only).unwrap();
        let latin = with_fonts
            .svg_thumbnail(&SourceFile::open(&latin_path).unwrap(), 240)
            .await
            .unwrap();
        let drawn = with_fonts.svg_thumbnail(&source, 240).await.unwrap();
        assert!(opaque_pixels(&latin) > 50, "Latin text must be drawn");
        assert!(
            opaque_pixels(&drawn) > opaque_pixels(&latin) + 50,
            "the Han characters must be drawn through the fallback fonts too"
        );
    }
}
