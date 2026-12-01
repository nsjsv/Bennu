use super::*;

const FIRA_SANS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../vendor/iced_graphics/fonts/FiraSans-Regular.ttf"
);
/// 只有几个图标、没有拉丁字母的字体。
const ICON_FONT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../vendor/iced_graphics/fonts/Iced-Icons.ttf"
);

fn specimen_of(path: &str, width: u32) -> Result<Specimen, FontError> {
    specimen(
        &Source::open_path(std::path::Path::new(path)).unwrap(),
        width,
    )
}

fn ink_pixels(specimen: &Specimen) -> usize {
    specimen
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| pixel[3] > 0)
        .count()
}

#[test]
fn a_text_font_gets_its_facts_and_a_specimen_of_the_asked_width() {
    let specimen = specimen_of(FIRA_SANS, 1200).unwrap();
    assert_eq!(specimen.facts.family, "Fira Sans");
    assert_eq!(specimen.facts.style.as_deref(), Some("Regular"));
    assert!(specimen.facts.glyph_count > 500);
    assert_eq!(specimen.facts.outlines, FontOutlines::TrueType);
    assert_eq!(specimen.facts.faces, 1);
    assert!(!specimen.facts.variable);
    assert_eq!(specimen.pixels.width, 1200);
    assert!(specimen.pixels.height > 300 && specimen.pixels.height <= FONT_SPECIMEN_MAX_HEIGHT);
    assert_eq!(
        Some(specimen.rgba.len()),
        specimen.pixels.rgba_bytes(),
        "one RGBA pixel per pixel"
    );
    assert!(ink_pixels(&specimen) > 5_000, "the sample lines are drawn");
    // 字迹是黑的，底是透明的。
    assert!(specimen
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .all(|pixel| pixel[3] == 0 || pixel[..3] == [0, 0, 0]));
}

#[test]
fn a_narrower_specimen_scales_the_layout_down() {
    let wide = specimen_of(FIRA_SANS, 1200).unwrap();
    let narrow = specimen_of(FIRA_SANS, 600).unwrap();
    assert_eq!(narrow.pixels.width, 600);
    assert!(narrow.pixels.height < wide.pixels.height);
    assert!(ink_pixels(&narrow) > 1_000);
}

#[test]
fn lines_the_font_cannot_draw_are_left_out() {
    // Fira Sans 有拉丁、西里尔、希腊，没有汉字、假名、谚文：这些行不画（缺字会画成方框）。
    let family = "Fira Sans";
    let source = Source::open_path(std::path::Path::new(FIRA_SANS)).unwrap();
    let mut database = fontdb::Database::new();
    let ids = database.load_font_source(fontdb::Source::Binary(Arc::new(source.map().unwrap())));
    let lines = database
        .with_face_data(ids[0], |data, index| {
            lines_of(&ttf_parser::Face::parse(data, index).unwrap(), family, 1.0)
        })
        .unwrap();
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert!(texts.contains(&"ABCDEFGHIJKLMNOPQRSTUVWXYZ"));
    assert!(texts.iter().any(|text| text.starts_with("Съешь")));
    assert!(!texts.iter().any(|text| text.contains("天地")));
    assert!(!texts.iter().any(|text| text.contains("いろは")));
    assert!(lines.iter().all(|line| line.size >= 6.0));
}

#[test]
fn a_font_without_letters_shows_its_first_characters() {
    let specimen = specimen_of(ICON_FONT, 1200).unwrap();
    assert_eq!(specimen.facts.family, "Iced-Icons");
    assert!(ink_pixels(&specimen) > 500, "the icons are drawn");
}

#[test]
fn a_file_that_is_not_a_font_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("fake.ttf");
    std::fs::write(&path, b"this is not a font at all").unwrap();
    let outcome = specimen(&Source::open_path(&path).unwrap(), 1200);
    assert!(matches!(outcome, Err(FontError::NoFont)), "{outcome:?}");
}

#[test]
fn text_in_the_markup_cannot_break_out_of_it() {
    assert_eq!(xml_escape("a<b>&\u{7}c\u{FFFF}"), "a&lt;b&gt;&amp;c");
}
