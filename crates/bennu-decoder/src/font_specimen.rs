//! 字体样张：把字体文件映射进来，用它排几行样字，画成黑色字迹、透明底的图。排版和渲染都是 resvg 做的
//! （和 SVG 同一条路），字体只会进这个锁死的进程。

use std::fmt::Write as _;
use std::sync::Arc;

use resvg::usvg::fontdb;
use sandboxed_decoding::protocol::{
    FontFacts, FontOutlines, PixelSize, SvgView, FONT_SPECIMEN_MAX_HEIGHT, FONT_SPECIMEN_MAX_WIDTH,
};

use crate::source::Source;
use crate::svg::{SvgDocument, SvgError};

/// 版面的尺寸都按这个宽度定，实际宽度不同时整体按比例放缩。
const BASIS_WIDTH: f32 = 1200.0;
const MARGIN: f32 = 48.0;
const TITLE_SIZE: f32 = 56.0;
/// 一行的高度是字号的这么多倍（字体自己的行距不一，用统一的值版面才整齐）。
const LINE_HEIGHT: f32 = 1.45;
/// 没有任何样字能用时（图标字体）改画字体里最前面的这些字符，一行这么多个。
const GRID_GLYPHS: usize = 96;
const GRID_PER_ROW: usize = 12;
const GRID_SIZE: f32 = 40.0;
const GRID_SPACING: f32 = 16.0;

/// 样字：一行字，和它按这些字号各排一行。字体缺其中任何一个字就整行不画（缺字会画成方框）。
struct Sample {
    text: &'static str,
    sizes: &'static [f32],
}

const SAMPLES: &[Sample] = &[
    Sample {
        text: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        sizes: &[40.0],
    },
    Sample {
        text: "abcdefghijklmnopqrstuvwxyz",
        sizes: &[40.0],
    },
    Sample {
        text: "0123456789",
        sizes: &[40.0],
    },
    Sample {
        text: "The quick brown fox jumps over the lazy dog",
        sizes: &[14.0, 20.0, 28.0, 40.0],
    },
    Sample {
        text: "Съешь ещё этих мягких французских булок",
        sizes: &[28.0],
    },
    Sample {
        text: "Ξεσκεπάζω την ψυχοφθόρα βδελυγμία",
        sizes: &[28.0],
    },
    Sample {
        text: "天地玄黄 宇宙洪荒 日月盈昃 辰宿列张",
        sizes: &[36.0],
    },
    Sample {
        text: "いろはにほへと ちりぬるを アイウエオ",
        sizes: &[32.0],
    },
    Sample {
        text: "다람쥐 헌 쳇바퀴에 타고파",
        sizes: &[32.0],
    },
];

/// 符号一行：字体有哪些就画哪些。
const PUNCTUATION: &str = "!?&@#%$()[]{}<>+-=/*";
const PUNCTUATION_SIZE: f32 = 40.0;

#[derive(Debug, thiserror::Error)]
pub enum FontError {
    #[error("could not read the font file: {0}")]
    Read(#[from] std::io::Error),
    #[error("this file holds no font that can be shown")]
    NoFont,
    #[error(transparent)]
    Render(#[from] SvgError),
}

#[derive(Debug)]
pub struct Specimen {
    pub facts: FontFacts,
    pub pixels: PixelSize,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
struct Line {
    text: String,
    size: f32,
    letter_spacing: f32,
}

pub fn specimen(source: &Source, width: u32) -> Result<Specimen, FontError> {
    let width = width.clamp(1, FONT_SPECIMEN_MAX_WIDTH);
    let mut database = fontdb::Database::new();
    // SAFETY（映射）：见 `Source::map`——被截短只会让这个 worker 崩掉。
    let ids = database.load_font_source(fontdb::Source::Binary(Arc::new(source.map()?)));
    let id = *ids.first().ok_or(FontError::NoFont)?;
    let info = database.face(id).ok_or(FontError::NoFont)?;
    let family = info
        .families
        .first()
        .map(|(name, _)| name.clone())
        .ok_or(FontError::NoFont)?;
    let style = match info.style {
        fontdb::Style::Normal => "normal",
        fontdb::Style::Italic => "italic",
        fontdb::Style::Oblique => "oblique",
    };
    let weight = info.weight.0;
    let faces = u32::try_from(ids.len()).unwrap_or(u32::MAX);
    let scale = width as f32 / BASIS_WIDTH;
    let (facts, lines) = database
        .with_face_data(id, |data, index| {
            let face = ttf_parser::Face::parse(data, index).ok()?;
            Some((
                facts_of(&face, &family, faces),
                lines_of(&face, &family, scale),
            ))
        })
        .flatten()
        .ok_or(FontError::NoFont)?;

    let (markup, height) = markup_of(&lines, width, scale, weight, style);
    // 样张用 `sans-serif` 一个名字指到这套字体：族名是字体作者写的，不放进 SVG 的属性里。
    database.set_sans_serif_family(family);
    let document = SvgDocument::from_markup(&markup, database)?;
    let pixels = PixelSize { width, height };
    let view = SvgView {
        x: 0.0,
        y: 0.0,
        width: width as f32,
        height: height as f32,
    };
    let rgba = document.render(view, pixels)?;
    Ok(Specimen {
        facts,
        pixels,
        rgba,
    })
}

fn facts_of(face: &ttf_parser::Face<'_>, family: &str, faces: u32) -> FontFacts {
    let name_of = |ids: &[u16]| {
        ids.iter().find_map(|id| {
            face.names()
                .into_iter()
                .filter(|name| name.name_id == *id)
                .find_map(|name| name.to_string())
        })
    };
    let tables = face.tables();
    FontFacts {
        family: family.to_owned(),
        style: name_of(&[
            ttf_parser::name_id::TYPOGRAPHIC_SUBFAMILY,
            ttf_parser::name_id::SUBFAMILY,
        ]),
        full_name: name_of(&[ttf_parser::name_id::FULL_NAME]),
        version: name_of(&[ttf_parser::name_id::VERSION]),
        glyph_count: face.number_of_glyphs(),
        outlines: if tables.glyf.is_some() {
            FontOutlines::TrueType
        } else if tables.cff.is_some() || tables.cff2.is_some() {
            FontOutlines::Cff
        } else {
            FontOutlines::Unknown
        },
        variable: face.is_variable(),
        monospaced: face.is_monospaced(),
        faces,
    }
}

/// 这套字体排得出来的几行：先是族名，再是它覆盖的文字的样字；一行都没有（图标字体）就画最前面的
/// 一些字符。
fn lines_of(face: &ttf_parser::Face<'_>, family: &str, scale: f32) -> Vec<Line> {
    let ruler = Ruler { face };
    let fit =
        |text: String, size: f32, letter_spacing: f32| ruler.fit(text, size, letter_spacing, scale);
    let mut lines: Vec<Line> = Vec::new();
    if ruler.covers(family) {
        lines.extend(fit(family.to_owned(), TITLE_SIZE, 0.0));
    }
    let title_lines = lines.len();
    for sample in SAMPLES.iter().filter(|sample| ruler.covers(sample.text)) {
        for size in sample.sizes {
            lines.extend(fit(sample.text.to_owned(), *size, 0.0));
        }
    }
    let punctuation: String = PUNCTUATION
        .chars()
        .filter(|ch| ruler.covers_char(*ch))
        .collect();
    if punctuation.chars().count() >= 3 {
        lines.extend(fit(punctuation, PUNCTUATION_SIZE, 8.0));
    }
    if lines.len() == title_lines {
        for row in leading_characters(face).chunks(GRID_PER_ROW) {
            lines.extend(fit(row.iter().collect(), GRID_SIZE, GRID_SPACING));
        }
    }
    lines
}

struct Ruler<'a, 'b> {
    face: &'a ttf_parser::Face<'b>,
}

impl Ruler<'_, '_> {
    /// 排成一行；排不下的缩小字号，不裁掉。太小看不清的不要这一行。
    fn fit(&self, text: String, size: f32, letter_spacing: f32, scale: f32) -> Option<Line> {
        let available = (BASIS_WIDTH - 2.0 * MARGIN) * scale;
        let em = self.em_width(&text);
        if em <= 0.0 {
            return None;
        }
        let spacing = letter_spacing * scale * text.chars().count() as f32;
        let size = (size * scale).min((available - spacing) / em);
        (size >= 6.0).then_some(Line {
            text,
            size,
            letter_spacing: letter_spacing * scale,
        })
    }

    fn covers_char(&self, ch: char) -> bool {
        self.face.glyph_index(ch).is_some()
    }

    /// 空白不算：字体没有空格字形时 SVG 照样排得出间隔。
    fn covers(&self, text: &str) -> bool {
        text.chars()
            .filter(|ch| !ch.is_whitespace())
            .all(|ch| self.covers_char(ch))
    }

    /// 按字形宽度加起来，以字号为 1（没有字距调整，只用来估一行排得下排不下）。
    fn em_width(&self, text: &str) -> f32 {
        let units = f32::from(self.face.units_per_em().max(1));
        text.chars()
            .map(|ch| {
                self.face
                    .glyph_index(ch)
                    .and_then(|glyph| self.face.glyph_hor_advance(glyph))
                    .map_or(0.0, f32::from)
                    / units
            })
            .sum()
    }
}

/// 字体里按码点从小到大最前面的一些能画的字符（图标字体样张用）。
fn leading_characters(face: &ttf_parser::Face<'_>) -> Vec<char> {
    let mut codepoints = Vec::new();
    for subtable in face
        .tables()
        .cmap
        .iter()
        .flat_map(|cmap| cmap.subtables)
        .filter(|subtable| subtable.is_unicode())
    {
        subtable.codepoints(|codepoint| codepoints.push(codepoint));
    }
    codepoints.sort_unstable();
    codepoints.dedup();
    codepoints
        .into_iter()
        .filter_map(char::from_u32)
        .filter(|ch| is_xml_char(*ch) && !ch.is_control() && !ch.is_whitespace())
        .filter(|ch| face.glyph_index(*ch).is_some_and(|glyph| glyph.0 != 0))
        .take(GRID_GLYPHS)
        .collect()
}

/// XML 1.0 允许出现的字符里，再去掉“非字符”：SVG 解析器会拒绝它们。
fn is_xml_char(ch: char) -> bool {
    let code = u32::from(ch);
    !((0xFDD0..=0xFDEF).contains(&code) || (code & 0xFFFE) == 0xFFFE)
}

/// SVG 文本和高度（像素）。
fn markup_of(lines: &[Line], width: u32, scale: f32, weight: u16, style: &str) -> (String, u32) {
    let mut y = MARGIN * scale;
    let mut texts = String::new();
    for line in lines {
        let baseline = y + line.size;
        let _ = write!(
            texts,
            r##"<text x="{x}" y="{baseline}" font-family="sans-serif" font-size="{size}" font-weight="{weight}" font-style="{style}" letter-spacing="{spacing}" fill="#000000">{text}</text>"##,
            x = MARGIN * scale,
            size = line.size,
            spacing = line.letter_spacing,
            text = xml_escape(&line.text),
        );
        y += line.size * LINE_HEIGHT;
    }
    let height = ((y + MARGIN * scale).ceil() as u32).clamp(1, FONT_SPECIMEN_MAX_HEIGHT);
    let markup = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">{texts}</svg>"#
    );
    (markup, height)
}

fn xml_escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            ch if is_xml_char(ch) && !ch.is_control() => escaped.push(ch),
            _ => {}
        }
    }
    escaped
}

#[cfg(test)]
#[path = "font_specimen_tests.rs"]
mod tests;
