//! 界面用哪些字体：跟随系统（fontconfig）或用户在设置里选的，以及汉字等的回退。

use std::sync::{Arc, OnceLock};

use cosmic_text::{fontconfig_faces, fontdb, skrifa, Fallback, FontSystem};
use skrifa::MetadataProvider;
use tondo::fonts::{adopt_system_fonts, CjkFallback};
use unicode_script::UnicodeScript;

/// 定下来的界面字体：字体库（只是字体信息，字体文件按需映射）、回退和界面语言（排版库拿走以后读不回来，
/// 留一份）。SVG 里的字、拖出去的图标上的字、终端的格宽都照它。
struct InterfaceFonts {
    database: Arc<fontdb::Database>,
    fallback: CjkFallback,
    locale: String,
}

static INTERFACE_FONTS: OnceLock<InterfaceFonts> = OnceLock::new();

/// 按用户选的字体（空串 = 跟随系统）定下界面字体和等宽字体，给汉字找黑体。怎么挑见
/// [`tondo::fonts::adopt_system_fonts`]。一个进程定一次：在第一次用 [`interface_font_database`]、
/// [`fallback_families`]、[`monospace_advance_em`] 之前调；没调过时按跟随系统定。
pub fn adopt_font_families(interface: &str, monospace: &str) {
    tondo::fonts::ask_fontconfig_ahead();
    if INTERFACE_FONTS
        .set(interface_fonts(interface, monospace))
        .is_err()
    {
        tracing::warn!(
            "interface fonts were already chosen; the new choice applies after a restart"
        );
    }
}

fn interface_fonts(interface: &str, monospace: &str) -> InterfaceFonts {
    let (adopted, fallback) = adopt_system_fonts(FontSystem::new(), interface, monospace);
    let (locale, database) = adopted.into_locale_and_db();
    InterfaceFonts {
        database: Arc::new(database),
        fallback,
        locale,
    }
}

fn chosen() -> &'static InterfaceFonts {
    INTERFACE_FONTS.get_or_init(|| interface_fonts("", ""))
}

/// 界面的字体库（家族别名已经指到界面字体、等宽字体上）：画 SVG 时用。
pub fn interface_font_database() -> Arc<fontdb::Database> {
    Arc::clone(&chosen().database)
}

/// 一份按界面字体排字的排版库（家族别名、回退都和界面一样）：要在界面之外量字的地方（PDF 里一个词的每个字多宽）用。
/// 建一份要复制字体列表，按线程留着用，别每次建。
pub fn interface_font_system() -> FontSystem {
    let fonts = chosen();
    FontSystem::new_with_locale_and_db_and_fallback(
        fonts.locale.clone(),
        fontdb::Database::clone(&fonts.database),
        fonts.fallback,
    )
}

/// 界面字体没有 `ch` 时依次试的家族，和界面排字同一个顺序（先按文字系统，再通用的）：SVG 里的字
/// 缺字时也这样找，同一个字在 SVG 里和界面上长得一样。
pub fn fallback_families(ch: char) -> Vec<&'static str> {
    let fonts = chosen();
    let (fallback, locale): (&dyn Fallback, &str) = (&fonts.fallback, &fonts.locale);
    fallback
        .script_fallback(ch.script(), locale)
        .iter()
        .chain(fallback.common_fallback())
        .copied()
        .collect()
}

/// 等宽字体一个字符多宽（单位 em），终端按它划格子：用户能换等宽字体，各款宽度不同
/// （0.5em～0.6em 都常见），写死的话字和光标、选区会错开。字体在启动时定下，量一次就够。
pub fn monospace_advance_em() -> f32 {
    static ADVANCE: OnceLock<f32> = OnceLock::new();
    *ADVANCE.get_or_init(|| measure_monospace_advance(&chosen().database))
}

fn measure_monospace_advance(database: &fontdb::Database) -> f32 {
    let query = fontdb::Query {
        families: &[fontdb::Family::Monospace],
        ..fontdb::Query::default()
    };
    database
        .query(&query)
        .and_then(|id| latin_advances(database, id, ['0']))
        .map(|[zero]| zero)
        // 系统一个等宽字体都没有：取多数等宽字体的宽度，cosmic-text 回退到的字体也差不多。
        .unwrap_or(0.6)
}

/// 系统里装了的字体家族，给设置里选。读字体文件，在后台线程调用。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstalledFonts {
    /// 全部家族，按名字排序。
    pub families: Vec<String>,
    /// 其中拉丁字母等宽的（「i」和「M」一样宽）：中日韩等宽字体的汉字占两格，也算。
    pub monospace: Vec<String>,
}

pub fn installed_fonts() -> InstalledFonts {
    let mut database = fontdb::Database::new();
    fontconfig_faces::load_system_faces(&mut database);
    let mut families: Vec<(String, fontdb::ID)> = Vec::new();
    for face in database.faces() {
        let Some((name, _)) = face.families.first() else {
            continue;
        };
        // 同一家族取常规体判断等宽：粗体、斜体的宽度与它一致。
        match families.iter_mut().find(|(known, _)| known == name) {
            Some(entry)
                if face.weight == fontdb::Weight::NORMAL && face.style == fontdb::Style::Normal =>
            {
                entry.1 = face.id;
            }
            Some(_) => {}
            None => families.push((name.clone(), face.id)),
        }
    }
    families.sort_by_cached_key(|(name, _)| name.to_lowercase());
    let monospace = families
        .iter()
        .filter(|(_, id)| has_monospace_latin(&database, *id))
        .map(|(name, _)| name.clone())
        .collect();
    InstalledFonts {
        families: families.into_iter().map(|(name, _)| name).collect(),
        monospace,
    }
}

/// 字体文件头里的「等宽」标记不可靠（中日韩等宽字体常不标），按字形宽度看。
fn has_monospace_latin(database: &fontdb::Database, id: fontdb::ID) -> bool {
    latin_advances(database, id, ['i', 'M']).is_some_and(|[i, m]| i == m)
}

/// 这款字体里几个字的 advance，单位 em；缺字返回 `None`。
fn latin_advances<const N: usize>(
    database: &fontdb::Database,
    id: fontdb::ID,
    characters: [char; N],
) -> Option<[f32; N]> {
    database
        .with_face_data(id, |data, index| {
            let font = skrifa::FontRef::from_index(data, index).ok()?;
            let charmap = font.charmap();
            let size = skrifa::instance::Size::unscaled();
            let location = skrifa::instance::LocationRef::default();
            // 用字体单位除以 em 大小，和 cosmic-text 排版的算法一致；按 1px 字号缩放有定点误差，
            // 一行几十格就和排出来的字差开了。
            let units_per_em = f32::from(font.metrics(size, location).units_per_em);
            let metrics = font.glyph_metrics(size, location);
            let mut advances = [0.0; N];
            for (advance, character) in advances.iter_mut().zip(characters) {
                *advance = metrics.advance_width(charmap.map(character)?)? / units_per_em;
            }
            Some(advances)
        })
        .flatten()
}

#[cfg(test)]
#[path = "font_families_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "font_list_tests.rs"]
mod font_list_tests;
