use super::*;
use cosmic_text::FontSystem;

const FIRA_SANS_REGULAR: &[u8] = include_bytes!("../../tondo/test-data/fonts/FiraSans-Regular.ttf");
use unicode_script::Script;

/// 用 Fira Sans 的字形造出给定名字、字重的字体家族。
fn database_with_faces(faces: &[(&str, u16)]) -> fontdb::Database {
    let mut database = fontdb::Database::new();
    for &(family, weight) in faces {
        let ids = database.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(
            FIRA_SANS_REGULAR,
        )));
        for id in ids {
            let mut face = database.face(id).expect("loaded face").clone();
            database.remove_face(id);
            face.families = vec![(family.to_owned(), fontdb::Language::English_UnitedStates)];
            face.weight = fontdb::Weight(weight);
            database.push_face_info(face);
        }
    }
    database
}

fn database_with_families(families: &[&str]) -> fontdb::Database {
    database_with_faces(
        &families
            .iter()
            .map(|family| (*family, 400))
            .collect::<Vec<_>>(),
    )
}

/// 比例字体（Fira Sans 的 i 比 M 窄）不进等宽列表。
#[test]
fn a_proportional_font_is_not_monospace() {
    let mut database = fontdb::Database::new();
    database.load_font_data(FIRA_SANS_REGULAR.to_vec());
    let id = database.faces().next().expect("Fira Sans face").id;
    assert!(!has_monospace_latin(&database, id));
}

/// 终端的格子和排出来的字一样宽：一段 run 里第 n 个字正好落在第 n 格。
#[test]
fn a_terminal_cell_is_as_wide_as_a_laid_out_monospace_glyph() {
    let mut database = database_with_families(&["Grid Mono"]);
    database.set_monospace_family("Grid Mono");
    let advance = measure_monospace_advance(&database) * 14.0;
    let mut font_system = FontSystem::new_with_locale_and_db("en-US".to_owned(), database);
    let positions: Vec<f32> = glyphs_laid_out(&mut font_system, &"0".repeat(80), 14.0)
        .iter()
        .map(|glyph| glyph.x)
        .collect();
    assert_eq!(positions.len(), 80);
    for (column, x) in positions.into_iter().enumerate() {
        assert!(
            (x - column as f32 * advance).abs() < 1e-3,
            "{column}: {x} vs {advance}"
        );
    }
}

/// 同一个字形不管排在一行的哪里、缩放多少，都落在整像素上、只有一种点阵（亚像素档位为 0）。
#[test]
fn glyphs_land_on_whole_device_pixels() {
    let mut font_system = FontSystem::new_with_locale_and_db(
        "en-US".to_owned(),
        database_with_families(&["Grid Sans"]),
    );
    let glyphs = glyphs_laid_out(&mut font_system, "states states states", 13.0);
    for scale in [1.0, 1.25, 1.5, 1.75] {
        for glyph in &glyphs {
            let physical = glyph.physical((3.4, 0.0), scale);
            assert_eq!(physical.cache_key.x_bin, cosmic_text::SubpixelBin::Zero);
            let exact = glyph.x.mul_add(scale, 3.4);
            assert!((physical.x as f32 - exact).abs() <= 0.5, "{scale}: {exact}");
        }
    }
}

fn glyphs_laid_out(
    font_system: &mut FontSystem,
    text: &str,
    size: f32,
) -> Vec<cosmic_text::LayoutGlyph> {
    let mut buffer = cosmic_text::Buffer::new(font_system, cosmic_text::Metrics::new(size, size));
    buffer.set_text(
        font_system,
        text,
        &cosmic_text::Attrs::new().family(cosmic_text::Family::Monospace),
        cosmic_text::Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(font_system, false);
    buffer
        .layout_runs()
        .flat_map(|run| run.glyphs.to_vec())
        .collect()
}

fn faces_used(font_system: &mut FontSystem, family: cosmic_text::Family<'_>) -> Vec<String> {
    let mut buffer = cosmic_text::Buffer::new(font_system, cosmic_text::Metrics::new(13.0, 17.0));
    buffer.set_text(
        font_system,
        "abc",
        &cosmic_text::Attrs::new().family(family),
        cosmic_text::Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(font_system, false);
    let mut used: Vec<String> = Vec::new();
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            let name = font_system.db().face(glyph.font_id).expect("face").families[0]
                .0
                .clone();
            if !used.contains(&name) {
                used.push(name);
            }
        }
    }
    used
}

/// 只有 500 字重的家族（「Weighted」，另有 400 的「Decoy」）照样用得上：选它当界面字体时直接用它，作为回退列表里的一项时也用它，
/// 不会被别的 400 字重字体顶掉（排版库只认字重正好相等时，文泉驿正黑就是这样被跳过的）。
#[test]
fn a_family_without_a_regular_weight_is_still_used() {
    let mut chosen = FontSystem::new_with_locale_and_db(
        "en-US".to_owned(),
        database_with_faces(&[("Weighted", 500), ("Decoy", 400)]),
    );
    assert_eq!(
        faces_used(&mut chosen, cosmic_text::Family::Name("Weighted")),
        ["Weighted"]
    );

    struct WeightedFallback;
    impl Fallback for WeightedFallback {
        fn common_fallback(&self) -> &[&'static str] {
            &["Weighted"]
        }
        fn forbidden_fallback(&self) -> &[&'static str] {
            &[]
        }
        fn script_fallback(&self, _script: Script, _locale: &str) -> &[&'static str] {
            &[]
        }
    }
    let mut fallback = FontSystem::new_with_locale_and_db_and_fallback(
        "en-US".to_owned(),
        database_with_faces(&[("Weighted", 500), ("Decoy", 400)]),
        WeightedFallback,
    );
    assert_eq!(
        faces_used(&mut fallback, cosmic_text::Family::Name("Missing")),
        ["Weighted"]
    );
}

/// 一个纯 ASCII 的词中间换了粗细时，换了的那段用它自己的字体排（vendor cosmic-text 的补丁：原来整词按
/// 词头那段的字体排，「report」只把「port」加粗做不到）。
#[test]
fn each_span_of_an_ascii_word_is_shaped_with_its_own_font() {
    let mut font_system = FontSystem::new_with_locale_and_db(
        "en-US".to_owned(),
        database_with_faces(&[("Grid Sans", 400), ("Grid Sans", 700)]),
    );
    let regular = cosmic_text::Attrs::new().family(cosmic_text::Family::Name("Grid Sans"));
    let bold = regular.clone().weight(cosmic_text::Weight::BOLD);
    let mut buffer =
        cosmic_text::Buffer::new(&mut font_system, cosmic_text::Metrics::new(13.0, 17.0));
    buffer.set_rich_text(
        &mut font_system,
        [("re", regular.clone()), ("port", bold)],
        &regular,
        cosmic_text::Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(&mut font_system, false);
    let weights: Vec<u16> = buffer
        .layout_runs()
        .flat_map(|run| run.glyphs.iter())
        .map(|glyph| font_system.db().face(glyph.font_id).expect("face").weight.0)
        .collect();
    assert_eq!(weights, [400, 400, 700, 700, 700, 700]);
}

/// 汉字一个个往后排，不会两个叠在一起：排字库的缓存曾把一段字形号（思源黑体里的「背」「胃」）当成附加符号、
/// 宽度清零。系统里没有这款字体时退到别的字体，照样该一个个往后排。
#[test]
fn ideographs_never_lose_their_width() {
    let sample = "窗口透明（背后模糊）胃肯脊";
    let mut fonts = FontSystem::new();
    let font_system = &mut fonts;
    let mut buffer = cosmic_text::Buffer::new(font_system, cosmic_text::Metrics::new(17.0, 22.0));
    buffer.set_text(
        font_system,
        sample,
        &cosmic_text::Attrs::new(),
        cosmic_text::Shaping::Advanced,
        None,
    );
    buffer.shape_until_scroll(font_system, false);
    let glyphs: Vec<_> = buffer
        .layout_runs()
        .flat_map(|run| run.glyphs.iter())
        .collect();
    assert_eq!(glyphs.len(), sample.chars().count());
    for pair in glyphs.windows(2) {
        assert!(
            pair[1].x > pair[0].x,
            "「{}」和「{}」叠在一起",
            &sample[pair[0].start..pair[0].end],
            &sample[pair[1].start..pair[1].end]
        );
    }
}

/// 回退的最后一步（界面字体、各文字的回退、常用回退都没有的字挨个字体找）只加载有缺的字的字体，找到的记下来；
/// 哪款都没有的字也不把字体都加载一遍（vendor cosmic-text 的补丁：原来每款都整个加载、留着）。
#[test]
fn the_last_fallback_loads_only_faces_with_the_missing_char() {
    use cosmic_text::{fontdb, Attrs, Buffer, FontSystem, Metrics, PlatformFallback, Shaping};

    const LATIN: &[u8] = include_bytes!("../../tondo/test-data/fonts/FiraSans-Regular.ttf");
    const ICONS: &[u8] = include_bytes!("../../tondo/test-data/fonts/Iced-Icons.ttf");
    let mut db = fontdb::Database::new();
    // 一堆没有这个字的字体排在前面，有它的排在最后。
    for _ in 0..20 {
        db.load_font_data(LATIN.to_vec());
    }
    db.load_font_data(ICONS.to_vec());
    db.set_sans_serif_family("Fira Sans");
    let mut fonts =
        FontSystem::new_with_locale_and_db_and_fallback("en-US".into(), db, PlatformFallback);
    let mut faces_of = |text: &str| {
        let mut buffer = Buffer::new(&mut fonts, Metrics::new(14.0, 20.0));
        buffer.set_text(&mut fonts, text, &Attrs::new(), Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts, false);
        let ids: Vec<_> = buffer
            .layout_runs()
            .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.font_id))
            .collect();
        let names: Vec<String> = ids
            .iter()
            .filter_map(|id| fonts.db().face(*id))
            .map(|face| face.families[0].0.clone())
            .collect();
        (names, fonts.loaded_font_count())
    };
    let (names, loaded) = faces_of("a\u{e800}b");
    assert_eq!(names, ["Fira Sans", "Iced-Icons", "Fira Sans"]);
    assert_eq!(loaded, 2, "只加载了界面字体和有这个字的那款");
    let (_, loaded) = faces_of("\u{e801}\u{f8ff}");
    assert_eq!(
        loaded, 2,
        "记下的直接用；哪款都没有的字也不把别的字体加载进来"
    );
}

/// 等宽的字也一样：等宽字体自己有的不看别的，没有的只加载有它的那款，不把装着的等宽字体都加载进来。
#[test]
fn a_monospace_line_loads_only_the_faces_it_draws_with() {
    use cosmic_text::{
        fontdb, Attrs, Buffer, Family, FontSystem, Metrics, PlatformFallback, Shaping,
    };

    const LATIN: &[u8] = include_bytes!("../../tondo/test-data/fonts/FiraSans-Regular.ttf");
    const ICONS: &[u8] = include_bytes!("../../tondo/test-data/fonts/Iced-Icons.ttf");
    let mut db = fontdb::Database::new();
    db.load_font_data(LATIN.to_vec());
    let latin = db.faces().next().expect("刚加载的").clone();
    for number in 0..20 {
        let family = format!("Mono {number}");
        db.push_face_info(fontdb::FaceInfo {
            families: vec![(family, fontdb::Language::English_UnitedStates)],
            monospaced: true,
            ..latin.clone()
        });
    }
    db.load_font_data(ICONS.to_vec());
    db.set_monospace_family("Mono 7");
    let mut fonts =
        FontSystem::new_with_locale_and_db_and_fallback("en-US".into(), db, PlatformFallback);
    let mut loaded_after = |text: &str| {
        let mut buffer = Buffer::new(&mut fonts, Metrics::new(14.0, 20.0));
        let attrs = Attrs::new().family(Family::Monospace);
        buffer.set_text(&mut fonts, text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts, false);
        fonts.loaded_font_count()
    };
    assert_eq!(loaded_after("let é = 1;"), 1, "自己有的字");
    assert_eq!(loaded_after("\u{e800}"), 2, "只多了有图标的那款");
}

/// 界面字体没装、各回退也没有时，头一款照样随便挑一款没禁掉的（不能因为还不知道缺什么就一款都不给）。
#[test]
fn without_the_interface_font_the_first_installed_face_is_used() {
    use cosmic_text::{fontdb, Attrs, Buffer, FontSystem, Metrics, PlatformFallback, Shaping};

    const LATIN: &[u8] = include_bytes!("../../tondo/test-data/fonts/FiraSans-Regular.ttf");
    let mut db = fontdb::Database::new();
    db.load_font_data(LATIN.to_vec());
    db.set_sans_serif_family("Not Installed Sans");
    let mut fonts =
        FontSystem::new_with_locale_and_db_and_fallback("en-US".into(), db, PlatformFallback);
    let mut buffer = Buffer::new(&mut fonts, Metrics::new(14.0, 20.0));
    buffer.set_text(&mut fonts, "abc", &Attrs::new(), Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut fonts, false);
    let glyphs = buffer
        .layout_runs()
        .map(|run| run.glyphs.len())
        .sum::<usize>();
    assert_eq!(glyphs, 3);
}
