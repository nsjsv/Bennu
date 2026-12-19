use super::*;
use iced::advanced::graphics::text::cosmic_text;

#[test]
fn takes_the_first_family_line() {
    assert_eq!(
        parse_fontconfig_family(b"Noto Sans\n"),
        Some("Noto Sans".to_owned())
    );
    assert_eq!(
        parse_fontconfig_family(b"  Noto Sans CJK SC \nignored"),
        Some("Noto Sans CJK SC".to_owned())
    );
}

#[test]
fn rejects_empty_output() {
    assert_eq!(parse_fontconfig_family(b""), None);
    assert_eq!(parse_fontconfig_family(b"   \n"), None);
}

/// sans-serif 先配了一款西文字体时，fontconfig 排在头一个的没有汉字；汉字要用排在后面、真正支持
/// 简中的黑体，按 fontconfig 的先后。日文宋体这种不支持简中的不算，支持简中的宋体也不算。
#[test]
fn han_candidates_are_the_sorted_families_that_support_the_language() {
    let sorted = "Noto Sans\u{1f}aa|af|en|fr\u{1e}\
WenQuanYi Micro Hei\u{1f}en|ja|zh-cn|zh-tw\u{1e}\
Source Han Serif JP\u{1f}en|ja\u{1e}\
WenQuanYi Micro Hei\u{1f}en|zh-cn\u{1e}\
Noto Serif CJK SC\u{1f}ja|ko|zh-cn\u{1e}\
Sarasa UI SC\u{1f}zh-cn\u{1e}\
Broken\u{1e}";
    let candidates = Candidates::parse(sorted.as_bytes());
    assert_eq!(
        candidates.sans_supporting("zh-cn"),
        ["WenQuanYi Micro Hei", "Sarasa UI SC"]
    );
    assert_eq!(candidates.sans_supporting("ja"), ["WenQuanYi Micro Hei"]);
    // zh-cn 只能整项相等，zh-cn 的前缀 zh 不算。
    assert!(candidates.sans_supporting("zh").is_empty());
}

/// 界面字一律黑体：宋体、明体、楷体、仿宋都认得出来，明说是黑体（带 Sans）的不误伤。
#[test]
fn song_ming_kai_and_fangsong_families_are_not_sans() {
    for family in [
        "Noto Serif CJK SC",
        "Source Han Serif",
        "思源宋体",
        "AR PL UMing CN",
        "AR PL UKai TW",
        "LXGW WenKai",
        "SimSun",
        "FangSong",
        "MS Mincho",
        "Nanum Myeongjo",
    ] {
        assert!(is_not_sans(family), "{family}");
    }
    for family in [
        "Noto Sans CJK SC",
        "Source Han Sans SC",
        "WenQuanYi Micro Hei",
        "Sarasa UI SC",
        "HarmonyOS Sans SC",
        "Microsoft Sans Serif",
        "Droid Sans Fallback",
    ] {
        assert!(!is_not_sans(family), "{family}");
    }
}

/// 有黑体时，支持中日韩的宋体一类全部禁掉，「随便找个有这个字的字体」那一步也落不到它们上面；
/// 西文的衬线字体不在其中。一款黑体都没有时不禁，不然中文全成方框。
#[test]
fn not_sans_cjk_families_are_forbidden_once_a_sans_family_exists() {
    let sorted = "Noto Sans\u{1f}en\u{1e}\
DejaVu Serif\u{1f}en|fr\u{1e}\
WenQuanYi Zen Hei\u{1f}zh-cn\u{1e}\
AR PL UMing CN\u{1f}zh-cn|zh-tw\u{1e}\
Noto Serif CJK JP\u{1f}ja\u{1e}";
    let candidates = Candidates::parse(sorted.as_bytes());
    let same = |family: &str, _region: HanRegion| family.to_owned();
    let not_sans = candidates.not_sans_cjk();
    assert_eq!(not_sans, ["AR PL UMing CN", "Noto Serif CJK JP"]);

    let with_sans = CjkFallback::new(
        HanRegion::Simplified,
        &candidates.sans_supporting("zh-cn"),
        same,
    )
    .forbidding(&not_sans);
    for family in &not_sans {
        assert!(
            with_sans.forbidden_fallback().contains(&family.as_str()),
            "{family}"
        );
    }
    assert!(!with_sans.forbidden_fallback().contains(&"DejaVu Serif"));

    let only_serif = CjkFallback::new(HanRegion::Simplified, &[], same).forbidding(&not_sans);
    assert!(!only_serif.forbidden_fallback().contains(&"AR PL UMing CN"));
}

/// 系统挑出的几款都排在 Noto CJK 前面，换成对应地区的版本后重复的只留一个。
#[test]
fn every_han_candidate_goes_before_noto() {
    let database = database_with_families(&["Sarasa UI J", "Sarasa UI SC"]);
    let fallback = CjkFallback::new(
        HanRegion::Simplified,
        &[
            "WenQuanYi Micro Hei".to_owned(),
            "Sarasa UI J".to_owned(),
            "Sarasa UI SC".to_owned(),
        ],
        |family, region| regional_variant(&database, family, region),
    );
    assert_eq!(
        fallback.script_fallback(Script::Han, "zh-CN"),
        ["WenQuanYi Micro Hei", "Sarasa UI SC", "Noto Sans CJK SC"]
    );
}

/// 界面语言决定汉字按哪个地区的写法；带地区的日文、韩文也要认出来（cosmic-text 只认光秃秃的 ja、ko）。
#[test]
fn the_interface_language_picks_the_han_region() {
    for (locale, region) in [
        ("zh-CN", HanRegion::Simplified),
        ("zh_CN", HanRegion::Simplified),
        ("zh-Hans-SG", HanRegion::Simplified),
        ("zh-TW", HanRegion::Taiwan),
        ("zh-Hant", HanRegion::Taiwan),
        ("zh-HK", HanRegion::HongKong),
        ("ja-JP", HanRegion::Japan),
        ("ja", HanRegion::Japan),
        ("ko-KR", HanRegion::Korea),
        ("en-US", HanRegion::Simplified),
        ("", HanRegion::Simplified),
    ] {
        assert_eq!(HanRegion::of_locale(locale), region, "{locale}");
    }
}

/// 汉字先用系统给的（换成对应地区的版本），再找对应写法的 Noto CJK；假名、谚文各按日、韩；
/// 别的文字照旧。
#[test]
fn cjk_scripts_fall_back_to_the_system_choice_then_noto() {
    let same = |family: &str, _region: HanRegion| family.to_owned();
    let fallback = CjkFallback::new(HanRegion::Taiwan, &["WenQuanYi Zen Hei".to_owned()], same);
    assert_eq!(
        fallback.script_fallback(Script::Han, "zh-TW"),
        ["WenQuanYi Zen Hei", "Noto Sans CJK TC"]
    );
    assert_eq!(
        fallback.script_fallback(Script::Katakana, "zh-TW"),
        ["WenQuanYi Zen Hei", "Noto Sans CJK JP"]
    );
    assert_eq!(
        fallback.script_fallback(Script::Hangul, "zh-TW"),
        ["WenQuanYi Zen Hei", "Noto Sans CJK KR"]
    );
    assert_eq!(
        fallback.script_fallback(Script::Arabic, "zh-TW"),
        PlatformFallback.script_fallback(Script::Arabic, "zh-TW")
    );

    let without_system = CjkFallback::new(HanRegion::Simplified, &[], same);
    assert_eq!(
        without_system.script_fallback(Script::Han, "zh-CN"),
        ["Noto Sans CJK SC"]
    );

    // 系统挑的是韩文版 Noto CJK：换成简中版以后与 Noto 那一项相同，不重复。
    let database = database_with_families(&["Noto Sans CJK KR", "Noto Sans CJK SC"]);
    let korean = CjkFallback::new(
        HanRegion::Simplified,
        &["Noto Sans CJK KR".to_owned()],
        |family, region| regional_variant(&database, family, region),
    );
    assert_eq!(
        korean.script_fallback(Script::Han, "zh-CN"),
        ["Noto Sans CJK SC"]
    );
    assert_eq!(
        korean.script_fallback(Script::Hangul, "zh-CN"),
        ["Noto Sans CJK KR"]
    );
}

/// 用 Fira Sans 的字形造出给定名字、字重的字体家族。
fn database_with_faces(faces: &[(&str, u16)]) -> fontdb::Database {
    let mut database = fontdb::Database::new();
    for &(family, weight) in faces {
        let ids = database.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(
            iced::advanced::graphics::text::FIRA_SANS_REGULAR,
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

/// 分地区命名的字体换成界面语言的版本（装着才换）；不分地区的原样。
#[test]
fn a_regional_cjk_family_is_swapped_for_the_interface_region() {
    let database = database_with_families(&[
        "Noto Sans CJK KR",
        "Noto Sans CJK SC",
        "Source Han Sans TW",
        "Sarasa UI J",
        "Sarasa UI SC",
    ]);
    let variant = |family, region| regional_variant(&database, family, region);
    assert_eq!(
        variant("Noto Sans CJK KR", HanRegion::Simplified),
        "Noto Sans CJK SC"
    );
    assert_eq!(
        variant("Sarasa UI J", HanRegion::Simplified),
        "Sarasa UI SC"
    );
    assert_eq!(
        variant("Noto Sans CJK SC", HanRegion::Korea),
        "Noto Sans CJK KR"
    );
    // 没装对应版本：保持原样。
    assert_eq!(
        variant("Source Han Sans TW", HanRegion::Simplified),
        "Source Han Sans TW"
    );
    assert_eq!(
        variant("WenQuanYi Zen Hei", HanRegion::Japan),
        "WenQuanYi Zen Hei"
    );
    assert_eq!(variant("Noto Sans", HanRegion::Simplified), "Noto Sans");
}

/// 选了没装的字体等于跟随系统；没选也跟随系统。
#[test]
fn a_missing_choice_follows_the_system() {
    let mut database = fontdb::Database::new();
    database.load_font_data(iced::advanced::graphics::text::FIRA_SANS_REGULAR.to_vec());
    let system = || Some("System Sans".to_owned());
    assert_eq!(
        chosen_or_system(&database, "Fira Sans", system()),
        Some("Fira Sans".to_owned())
    );
    assert_eq!(chosen_or_system(&database, "Gone Sans", system()), system());
    assert_eq!(chosen_or_system(&database, "", system()), system());
}

/// 比例字体（Fira Sans 的 i 比 M 窄）不进等宽列表。
#[test]
fn a_proportional_font_is_not_monospace() {
    let mut database = fontdb::Database::new();
    database.load_font_data(iced::advanced::graphics::text::FIRA_SANS_REGULAR.to_vec());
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

/// vendor 的 cryoglyph 着色器（字形边缘按 sRGB 混色换算覆盖率）能通过 WGSL 解析和校验：着色器平时
/// 要到程序启动、显卡驱动层编译时才会报错。
#[test]
fn the_vendored_text_shader_is_valid_wgsl() {
    let source = include_str!("../../../vendor/cryoglyph/src/shader.wgsl");
    let module = naga::front::wgsl::parse_str(source).expect("shader parses");
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .expect("shader validates");
    assert!(source.contains("fn blended_coverage("));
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
    let mut fonts = iced::advanced::graphics::text::font_system()
        .write()
        .expect("font system");
    let font_system = fonts.raw();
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

    const LATIN: &[u8] = include_bytes!("../../../vendor/iced_graphics/fonts/FiraSans-Regular.ttf");
    const ICONS: &[u8] = include_bytes!("../../../vendor/iced_graphics/fonts/Iced-Icons.ttf");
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

/// 界面字体没装、各回退也没有时，头一款照样随便挑一款没禁掉的（不能因为还不知道缺什么就一款都不给）。
#[test]
fn without_the_interface_font_the_first_installed_face_is_used() {
    use cosmic_text::{fontdb, Attrs, Buffer, FontSystem, Metrics, PlatformFallback, Shaping};

    const LATIN: &[u8] = include_bytes!("../../../vendor/iced_graphics/fonts/FiraSans-Regular.ttf");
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
