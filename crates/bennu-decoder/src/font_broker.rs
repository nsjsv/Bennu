//! SVG 文字要的字体：worker 自己一个字体文件都打不开，向主程序要（只读 fd），映射进来加进这次解析的
//! 字体库。已经加进来的字体先看能不能用，用不了才再问。

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use resvg::usvg::{fontdb, Font, FontFamily, FontResolver, FontStretch, FontStyle};
use sandboxed_decoding::protocol::{self, FontQuery, ParentMessage, WorkerMessage};

use crate::parent;

/// 一份 SVG 最多问这么多次（字体、缺字各算一次）。正常的图用到的字体、缺字的文字系统都是个位数；
/// 满是各不相同的生僻字的文件不能让主程序一个字一个字地查下去，问满了剩下的字就不画。
const MAX_FONT_REQUESTS: u32 = 64;

pub(crate) fn resolver() -> FontResolver<'static> {
    let asked = Arc::new(AtomicU32::new(0));
    let asked_for_fallback = asked.clone();
    FontResolver {
        select_font: Box::new(move |font, database| {
            let query = query_for(font);
            loaded_match(&query, database)
                .or_else(|| ask_for_font(&asked, &WorkerMessage::NeedFont(query), database))
        }),
        select_fallback: Box::new(move |ch, exclude, database| {
            let loaded = database
                .faces()
                .find(|face| !exclude.contains(&face.id) && has_char(database, face.id, ch))
                .map(|face| face.id);
            loaded
                .or_else(|| {
                    let message = WorkerMessage::NeedFallbackFont { ch };
                    ask_for_font(&asked_for_fallback, &message, database)
                })
                .filter(|id| !exclude.contains(id))
        }),
    }
}

fn has_char(database: &fontdb::Database, id: fontdb::ID, ch: char) -> bool {
    database
        .with_face_data(id, |data, index| {
            ttf_parser::Face::parse(data, index).ok()?.glyph_index(ch)
        })
        .flatten()
        .is_some()
}

fn query_for(font: &Font) -> FontQuery {
    FontQuery {
        families: font
            .families()
            .iter()
            .map(|family| match family {
                FontFamily::Serif => protocol::FontFamily::Serif,
                FontFamily::SansSerif => protocol::FontFamily::SansSerif,
                FontFamily::Cursive => protocol::FontFamily::Cursive,
                FontFamily::Fantasy => protocol::FontFamily::Fantasy,
                FontFamily::Monospace => protocol::FontFamily::Monospace,
                FontFamily::Named(name) => protocol::FontFamily::Named(name.clone()),
            })
            .collect(),
        weight: font.weight(),
        style: match font.style() {
            FontStyle::Normal => 0,
            FontStyle::Italic => 1,
            FontStyle::Oblique => 2,
        },
        stretch: match font.stretch() {
            FontStretch::UltraCondensed => 1,
            FontStretch::ExtraCondensed => 2,
            FontStretch::Condensed => 3,
            FontStretch::SemiCondensed => 4,
            FontStretch::Normal => 5,
            FontStretch::SemiExpanded => 6,
            FontStretch::Expanded => 7,
            FontStretch::ExtraExpanded => 8,
            FontStretch::UltraExpanded => 9,
        },
    }
}

/// 已加载的字体里按同样的规则挑：同一份 SVG 里多处写同一个字体时不重复问。
fn loaded_match(query: &FontQuery, database: &fontdb::Database) -> Option<fontdb::ID> {
    let families: Vec<fontdb::Family<'_>> = query
        .families
        .iter()
        .map(|family| match family {
            protocol::FontFamily::Serif => fontdb::Family::Serif,
            protocol::FontFamily::SansSerif => fontdb::Family::SansSerif,
            protocol::FontFamily::Cursive => fontdb::Family::Cursive,
            protocol::FontFamily::Fantasy => fontdb::Family::Fantasy,
            protocol::FontFamily::Monospace => fontdb::Family::Monospace,
            protocol::FontFamily::Named(name) => fontdb::Family::Name(name),
        })
        .filter(|family| matches!(family, fontdb::Family::Name(_)))
        .collect();
    if families.is_empty() {
        return None;
    }
    database.query(&fontdb::Query {
        families: &families,
        weight: fontdb::Weight(query.weight),
        ..fontdb::Query::default()
    })
}

fn ask_for_font(
    asked: &AtomicU32,
    message: &WorkerMessage,
    database: &mut Arc<fontdb::Database>,
) -> Option<fontdb::ID> {
    if asked.fetch_add(1, Ordering::Relaxed) >= MAX_FONT_REQUESTS {
        return None;
    }
    let answer = parent::ask(message)?;
    let ParentMessage::FontFile { face_index } = answer.message else {
        return None;
    };
    let file = std::fs::File::from(answer.fds.into_iter().next()?);
    // SAFETY: 字体文件是主程序以只读方式交来的；映射在字体库里一直留到这次解析结束。被别的进程
    // 截短会 SIGBUS——那只是这个 worker 崩掉，主程序把这次请求当失败。
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    let ids = Arc::make_mut(database).load_font_source(fontdb::Source::Binary(Arc::new(map)));
    ids.get(face_index as usize)
        .or_else(|| ids.first())
        .copied()
}
