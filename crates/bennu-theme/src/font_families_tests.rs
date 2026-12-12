use super::*;
use iced::advanced::graphics::text::cosmic_text;
use unicode_script::Script;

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
