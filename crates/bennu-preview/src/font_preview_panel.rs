//! 字体预览面板：族名、一行事实，下面是解码进程用这个字体排的样张。空格窗口、文件选择对话框和
//! 侧边面板共用。

use bennu_localization::tr;

use crate::font_preview::{FontFacts, FontOutlines};
use crate::text_status_bar::group_digits;

/// 「Regular · Fira Sans Regular」：档的名字和全名（全名和族名加档名一样时只说一遍）。
pub(crate) fn style_facts(facts: &FontFacts) -> Vec<String> {
    let mut parts: Vec<String> = facts.style.iter().cloned().collect();
    if let Some(full_name) = &facts.full_name {
        let is_family_and_style = parts
            .first()
            .is_some_and(|style| *full_name == format!("{} {style}", facts.family));
        if *full_name != facts.family && !is_family_and_style {
            parts.push(full_name.clone());
        }
    }
    parts
}

pub(crate) fn technical_facts(facts: &FontFacts) -> Vec<String> {
    let mut parts = Vec::new();
    match facts.outlines {
        FontOutlines::TrueType => parts.push(tr!("TrueType outlines")),
        FontOutlines::Cff => parts.push(tr!("PostScript outlines")),
        FontOutlines::Unknown => {}
    }
    if facts.variable {
        parts.push(tr!("Variable"));
    }
    if facts.monospaced {
        parts.push(tr!("Monospaced"));
    }
    parts.push(tr!("%1 glyphs", group_digits(u64::from(facts.glyph_count))));
    if facts.faces > 1 {
        parts.push(tr!("%1 faces in this collection", facts.faces.to_string()));
    }
    parts.extend(facts.version.iter().cloned());
    parts
}
